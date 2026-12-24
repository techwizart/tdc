"""Strict JSON and RFC 8785 canonical form, equal byte for byte to `tdc_schema::canon` in the Rust client."""
import hashlib
import json

MAX_DEPTH = 64
EXACT = 1 << 53


class Bad(ValueError):
    """The text is not JSON that both sides read in the same way."""


def es_number(x):
    """ECMAScript Number::toString for a finite double."""
    if x == 0:
        return "0"
    mantissa, _, exponent = ("%r" % abs(float(x))).partition("e")
    whole, _, frac = mantissa.partition(".")
    frac = "" if frac == "0" else frac
    digits = (whole + frac).lstrip("0")
    n = int(exponent or 0) + len(whole)
    if whole == "0":
        n = int(exponent or 0) - (len(frac) - len(frac.lstrip("0")))
    digits = digits.rstrip("0")
    k = len(digits)
    if k <= n <= 21:
        body = digits + "0" * (n - k)
    elif 0 < n <= 21:
        body = digits[:n] + "." + digits[n:]
    elif -6 < n <= 0:
        body = "0." + "0" * -n + digits
    else:
        e = n - 1
        body = digits[0] + ("." + digits[1:] if k > 1 else "") + "e" + ("-" if e < 0 else "+") + str(abs(e))
    return ("-" if x < 0 else "") + body


_ESCAPES = {'"': '\\"', "\\": "\\\\", "\b": "\\b", "\f": "\\f", "\n": "\\n", "\r": "\\r", "\t": "\\t"}


def _string(s, out):
    out.append('"')
    for c in s:
        if c in _ESCAPES:
            out.append(_ESCAPES[c])
        elif c < " ":
            out.append("\\u%04x" % ord(c))
        else:
            out.append(c)
    out.append('"')


def _write(v, out):
    if v is None:
        out.append("null")
    elif v is True:
        out.append("true")
    elif v is False:
        out.append("false")
    elif isinstance(v, int):
        # Integers outside the exact range of a double stay verbatim, as on the Rust side.
        out.append(str(v) if abs(v) > EXACT else es_number(v))
    elif isinstance(v, float):
        if v != v or v in (float("inf"), float("-inf")):
            raise Bad("numbers must be finite")
        out.append(es_number(v))
    elif isinstance(v, str):
        _string(v, out)
    elif isinstance(v, (list, tuple)):
        out.append("[")
        for i, x in enumerate(v):
            if i:
                out.append(",")
            _write(x, out)
        out.append("]")
    elif isinstance(v, dict):
        out.append("{")
        for i, k in enumerate(sorted(v, key=lambda k: k.encode("utf-16-be", "surrogatepass"))):
            if i:
                out.append(",")
            _string(k, out)
            out.append(":")
            _write(v[k], out)
        out.append("}")
    else:
        raise Bad("cannot represent %s" % type(v).__name__)


def canonical(v):
    out = []
    _write(v, out)
    return "".join(out)


def digest(v):
    try:
        return hashlib.sha256(canonical(v).encode("utf-8")).hexdigest()
    except UnicodeEncodeError:
        raise Bad("text holds a lone surrogate") from None


def same(a, b):
    """Equality of JSON values as the client sees it: 2 equals 2.0, null differs from absent."""
    return canonical(a) == canonical(b)


def _depth(text, limit):
    depth, inside, escaped = 0, False, False
    for c in text:
        if inside:
            if escaped:
                escaped = False
            elif c == "\\":
                escaped = True
            elif c == '"':
                inside = False
        elif c == '"':
            inside = True
        elif c in "[{":
            depth += 1
            if depth > limit:
                raise Bad("nested deeper than %d levels" % limit)
        elif c in "]}":
            depth -= 1


def _pairs(items):
    d = {}
    for k, v in items:
        if k in d:
            raise Bad("key %.60r occurs twice" % k)
        d[k] = v
    return d


def _int(text):
    if len(text) > 400:
        raise Bad("number is too long")
    n = int(text)
    if text.startswith("-") and n == 0 or not -(1 << 63) <= n < (1 << 64):
        return _float(text)
    return n


def _float(text):
    x = float(text)
    if x in (float("inf"), float("-inf")):
        raise Bad("number is out of range")
    return x


def _constant(text):
    raise Bad("%s is not JSON" % text)


def loads(data, depth=MAX_DEPTH):
    """Parses UTF-8 JSON. Rejects duplicate keys, non-finite numbers, lone surrogates and deep nesting."""
    try:
        text = data.decode("utf-8") if isinstance(data, (bytes, bytearray)) else data
        _depth(text, depth)
        v = json.loads(text, object_pairs_hook=_pairs, parse_int=_int, parse_float=_float, parse_constant=_constant)
        if "\\u" in text:
            canonical(v).encode("utf-8")
        return v
    except Bad:
        raise
    except (ValueError, RecursionError) as e:
        raise Bad("not valid JSON: %s" % str(e)[:120]) from None


def dumps(v):
    return json.dumps(v, ensure_ascii=False, allow_nan=False, separators=(",", ":"))
