"""Settings of the bridge: custom parameters of its component, with defaults for every one that is missing."""
import dataclasses
import ipaddress
import os
import re
import socket

# Parameter name: (default, label). A component of your own needs only the ones that differ.
PARAMETERS = {
    "Active": (True, "Active"),
    "Address": ("", "Address (empty: automatic)"),
    "Port": (9876, "Port"),
    "Tokenenv": ("", "Token Environment Variable"),
}
LIMITS = {
    "body_bytes": 32 << 20, "connections": 8, "queue": 16, "operations": 5000, "objects": 20000, "scan_operators": 50000,
    "request_ms": 60000, "read_ms": 5000, "files": 64, "files_bytes": 256 << 20,
    # How long one request may look at throw-away operators, before the next frame gets its turn.
    "detail_ms": 50,
    # The same for reading networks that are to be arranged.
    "networks_ms": 100,
}  # fmt: skip
LAN = [ipaddress.IPv4Network(n) for n in ("192.168.0.0/16", "10.0.0.0/8", "172.16.0.0/12")]


class SettingsError(ValueError):
    pass


def valid_name(n):
    return re.fullmatch(r"[A-Za-z_][A-Za-z0-9_]*", n) is not None


def valid_path(n):
    """A name inside the root. An operator in a component has a path, such as `leg/knee`."""
    return all(valid_name(p) for p in n.split("/"))


def folder(n):
    return n.rpartition("/")[0]


def address(text):
    """A loopback or private IPv4 literal. Wildcards, names and public addresses are refused."""
    try:
        a = ipaddress.IPv4Address(text)
    except (ValueError, TypeError):
        raise SettingsError("Address %r is not an IPv4 address" % (text,)) from None
    if str(a) != text or not (a.is_loopback or any(a in n for n in LAN)):
        raise SettingsError("Address %s is neither a loopback nor a private LAN address" % text)
    return text


def automatic():
    """The private address of this computer: the one it uses to reach the network, else any other, else loopback."""
    found = []
    try:
        with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as s:
            # Selects a route. Sends nothing.
            s.connect(("192.0.2.1", 9))
            found.append(s.getsockname()[0])
    except OSError:
        pass
    try:
        found.extend(sorted(socket.gethostbyname_ex(socket.gethostname())[2], reverse=True))
    except OSError:
        pass
    return next((a for a in found if any(ipaddress.IPv4Address(a) in n for n in LAN)), "127.0.0.1")


class Settings:
    def __init__(self, values=None, limits=None):
        v = {k: d for k, (d, _) in PARAMETERS.items()}
        v.update(values or {})
        self.active = bool(v["Active"])
        given = str(v["Address"] or "").strip()
        self.address = address(given) if given else automatic()
        self.port = int(v["Port"])
        if not 1024 <= self.port <= 65535:
            raise SettingsError("Port must be between 1024 and 65535")
        self.token_env = str(v["Tokenenv"] or "").strip() or None
        if self.token_env and not valid_name(self.token_env):
            raise SettingsError("Tokenenv must name an environment variable")
        self.limits = dict(LIMITS, **(limits or {}))

    def token(self, env=None):
        """The shared secret, or None when authentication is off. A broken setting never means anonymous."""
        if self.token_env is None:
            return None
        t = (os.environ if env is None else env).get(self.token_env, "")
        if not re.fullmatch(r"[A-Za-z0-9._~+/-]{16,512}=*", t):
            raise SettingsError("Tokenenv is set, but %s does not hold a usable secret (16 to 512 characters of A-Z a-z 0-9 . _ ~ + / -)" % self.token_env)
        return t


def read(comp, limits=None):
    values = {}
    for k in PARAMETERS:
        p = comp.par[k]
        if p is not None:
            values[k] = p.eval()
    return Settings(values, limits)


@dataclasses.dataclass(frozen=True)
class Scope:
    """One project in one component. Named by the client; the component is created when it does not exist."""

    project: str
    root: str
    # Components of people that this request looks into, because a plan may take them over. Names from the root.
    opened: tuple = dataclasses.field(default=(), compare=False)

    def __post_init__(self):
        parts = self.root.split("/")
        if not re.fullmatch(r"[A-Za-z0-9._-]{1,128}", self.project):
            raise SettingsError("malformed project id")
        if len(parts) < 3 or parts[0] or not all(valid_name(p) for p in parts[1:]) or parts[1] in ("sys", "ui", "local", "perform"):
            raise SettingsError("%r is not a component inside a project, such as /project1/tdl_sandbox" % self.root)

    @property
    def tag(self):
        return "tdl:" + self.project


def state_dir():
    base = os.environ.get("LOCALAPPDATA") or os.environ.get("XDG_STATE_HOME") or os.path.join(os.path.expanduser("~"), ".local", "state")
    return os.path.join(base, "tdl-bridge")
