"""Plain HTTP endpoint for the private LAN. Workers never see a TouchDesigner object."""
import hmac
import http.server
import os
import re
import socket
import socketserver
import threading

from . import canon
from .protocol import VERSIONS

PATH = "/mcp"
SINGLE = ("host", "origin", "authorization", "content-length", "content-type", "mcp-protocol-version", "transfer-encoding", "expect")


class _Reject(Exception):
    def __init__(self, status, message):
        super().__init__(message)
        self.status = status


class _Server(socketserver.ThreadingMixIn, http.server.HTTPServer):
    daemon_threads = True
    block_on_close = False
    request_queue_size = 16
    # On Windows this option would let a second process take the port as well.
    allow_reuse_address = os.name != "nt"

    def server_bind(self):
        if hasattr(socket, "SO_EXCLUSIVEADDRUSE"):
            self.socket.setsockopt(socket.SOL_SOCKET, socket.SO_EXCLUSIVEADDRUSE, 1)
        # HTTPServer would look up a host name here.
        socketserver.TCPServer.server_bind(self)
        self.server_name, self.server_port = self.server_address[:2]

    def process_request(self, request, client):
        if not self.slots.acquire(blocking=False):
            self.log("connection refused: too many connections")
            self.shutdown_request(request)
            return
        try:
            super().process_request(request, client)
        except Exception:
            self.slots.release()
            raise

    def process_request_thread(self, request, client):
        # A client that sends one byte at a time cannot hold a slot for ever.
        guard = threading.Timer(self.total, self._cut, (request,))
        guard.daemon = True
        guard.start()
        try:
            super().process_request_thread(request, client)
        finally:
            guard.cancel()
            self.slots.release()

    @staticmethod
    def _cut(request):
        try:
            request.shutdown(socket.SHUT_RDWR)
        except OSError:
            pass

    def handle_error(self, request, client):
        self.log("connection failed")


class _Handler(http.server.BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"
    server_version = "tdl-bridge"
    sys_version = ""

    def setup(self):
        self.timeout = self.server.read
        super().setup()

    def log_message(self, form, *args):
        pass

    def handle_expect_100(self):
        # The base class would invite the body here, before any check. `_head` refuses the header instead.
        return True

    def send_error(self, code, message=None, explain=None):
        # Also used by the base class for lines and headers that it cannot parse.
        self._reply(code, {"error": str(message or "malformed request")[:200]})

    def _reply(self, status, v, more=()):
        body = b"" if v is None else canon.dumps(v).encode("utf-8")
        self.close_connection = True
        self.send_response_only(status)
        if v is not None:
            self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(body)))
        self.send_header("Connection", "close")
        self.send_header("Cache-Control", "no-store")
        for k, x in more:
            self.send_header(k, x)
        self.end_headers()
        self.wfile.write(body)

    def _head(self):
        """Checks everything that can be checked without the body. Order: framing, address, origin, secret."""
        s, h = self.server, self.headers
        if h.defects:
            raise _Reject(400, "malformed headers")
        for k in SINGLE:
            if len(h.get_all(k) or []) > 1:
                raise _Reject(400, "the header %s occurs twice" % k)
        if self.request_version != "HTTP/1.1":
            raise _Reject(505, "HTTP/1.1 is required")
        if h.get("Transfer-Encoding") is not None or h.get("Expect") is not None:
            raise _Reject(400, "send the body with Content-Length")
        if h.get("Host") != s.authority:
            raise _Reject(421, "the Host header does not name this endpoint, %s" % s.authority)
        origin = h.get("Origin")
        if origin is not None and origin != "http://" + s.authority:
            raise _Reject(403, "requests from web pages are not accepted")
        given = h.get("Authorization")
        if s.token is None:
            if given is not None:
                raise _Reject(400, "authentication is off on this host, but the client sent credentials; remove token_env on the client or set Tokenenv on the bridge")
        else:
            m = re.fullmatch(r"Bearer ([\x21-\x7e]+)", given or "", re.I)
            if m is None or not hmac.compare_digest(m[1].encode(), s.token.encode()):
                raise _Reject(401, "this host requires the shared token")

    def _refuse(self, e):
        self.server.count("rejected")
        self.server.log("rejected %d: %s" % (e.status, e))
        more = [("WWW-Authenticate", "Bearer")] if e.status == 401 else [("Allow", "POST")] if e.status == 405 else []
        self._reply(e.status, {"error": str(e)}, more)

    def _other(self):
        try:
            self._head()
            raise _Reject(404 if self.path != PATH else 405, "only POST %s exists" % PATH)
        except _Reject as e:
            self._refuse(e)

    do_GET = do_HEAD = do_PUT = do_DELETE = do_OPTIONS = do_PATCH = do_TRACE = do_CONNECT = _other

    def do_POST(self):
        s = self.server
        try:
            self._head()
            if self.path != PATH:
                raise _Reject(404, "only POST %s exists" % PATH)
            if (self.headers.get("Content-Type") or "").split(";")[0].strip().lower() != "application/json":
                raise _Reject(415, "send application/json")
            version = self.headers.get("MCP-Protocol-Version")
            if version is not None and version not in VERSIONS:
                raise _Reject(400, "unsupported MCP protocol version")
            length = self.headers.get("Content-Length") or ""
            if not re.fullmatch(r"[0-9]{1,12}", length):
                raise _Reject(411, "a valid Content-Length is required")
            if int(length) > s.body:
                raise _Reject(413, "the request is larger than %d bytes" % s.body)
            data = self.rfile.read(int(length))
            if len(data) != int(length):
                raise _Reject(400, "the body ended early")
            try:
                message = canon.loads(data)
            except canon.Bad as e:
                raise _Reject(400, str(e)) from None
        except _Reject as e:
            return self._refuse(e)
        except (OSError, ValueError):
            self.close_connection = True
            return None
        s.count("requests")
        v = s.service.answer(message)
        try:
            if v is None:
                self._reply(202, None)
            else:
                self._reply(200, v)
        except OSError:
            s.log("the client left before the reply was sent")
        return None


class Listener:
    """One bound address and its worker threads."""

    def __init__(self, settings, token, service, log):
        self.authority = "%s:%d" % (settings.address, settings.port)
        self.counts, self._lock = {"requests": 0, "rejected": 0}, threading.Lock()
        try:
            s = _Server((settings.address, settings.port), _Handler)
        except OSError as e:
            raise RuntimeError(self._why(e, settings)) from None
        s.authority, s.token, s.service, s.log, s.count = self.authority, token, service, log, self._count
        s.slots = threading.BoundedSemaphore(settings.limits["connections"])
        s.body, s.read = settings.limits["body_bytes"], settings.limits["read_ms"] / 1000
        s.total = s.read * 2 + settings.limits["request_ms"] / 1000
        self._server = s
        self._thread = threading.Thread(target=s.serve_forever, kwargs={"poll_interval": 0.2}, name="tdl-bridge-http", daemon=True)
        self._thread.start()

    @staticmethod
    def _why(e, settings):
        import errno

        n = getattr(e, "winerror", None) or e.errno
        where = "%s:%d" % (settings.address, settings.port)
        if n in (errno.EADDRINUSE, 10048, 10013, errno.EACCES):
            return "cannot listen on %s: the port is in use or reserved" % where
        if n in (errno.EADDRNOTAVAIL, 10049):
            return "cannot listen on %s: this computer has no such address now; check the network and the DHCP reservation" % where
        return "cannot listen on %s: %s" % (where, e.strerror or type(e).__name__)

    def _count(self, k):
        with self._lock:
            self.counts[k] += 1

    def alive(self):
        return self._thread.is_alive()

    def close(self):
        self._server.shutdown()
        self._server.server_close()
        self._thread.join(3)
