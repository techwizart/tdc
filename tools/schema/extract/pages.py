"""Reads one page of the offline help. Standard library only; the pages are untrusted and never executed."""
import re
from html.parser import HTMLParser

VOID = {"area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "source", "track", "wbr"}
# A new block ends an open paragraph, a new item the one before it.
BLOCKS = {"address", "blockquote", "center", "div", "dl", "form", "h1", "h2", "h3", "h4", "h5", "h6", "hr", "ol", "p", "pre", "table", "ul"}
SAME = {"li": {"li"}, "tr": {"tr", "td", "th"}, "td": {"td", "th"}, "th": {"td", "th"}, "dt": {"dt", "dd"}, "dd": {"dt", "dd"}}
LISTS = {"li": {"ul", "ol"}, "tr": {"table"}, "td": {"table", "tr"}, "th": {"table", "tr"}, "dt": {"dl"}, "dd": {"dl"}}


class Node:
    def __init__(self, tag, attrs=()):
        self.tag, self.attrs, self.children = tag, dict(attrs), []

    def nodes(self):
        return [c for c in self.children if isinstance(c, Node)]

    def child(self, tag):
        return next((c for c in self.nodes() if c.tag == tag), None)

    def walk(self):
        stack = [self]
        while stack:
            n = stack.pop()
            yield n
            stack.extend(reversed(n.nodes()))

    def text(self):
        out, stack = [], [self]
        while stack:
            n = stack.pop()
            if isinstance(n, str):
                out.append(n)
            else:
                stack.extend(reversed(n.children))
        return "".join(out)


class _Tree(HTMLParser):
    def __init__(self):
        super().__init__(convert_charrefs=True)
        self.root = Node("")
        self.open = [self.root]

    def _close(self, tags, stop):
        """Ends the innermost open element of these kinds, unless one of `stop` stands in between."""
        for i in range(len(self.open) - 1, 0, -1):
            if self.open[i].tag in tags:
                del self.open[i:]
                return
            if self.open[i].tag in stop:
                return

    def handle_starttag(self, tag, attrs):
        if tag in BLOCKS:
            self._close({"p"}, {"div", "li", "table", "td", "ul", "ol"})
        if tag in SAME:
            self._close(SAME[tag], LISTS[tag])
        n = Node(tag, attrs)
        self.open[-1].children.append(n)
        if tag not in VOID:
            self.open.append(n)

    def handle_startendtag(self, tag, attrs):
        self.handle_starttag(tag, attrs)

    def handle_endtag(self, tag):
        self._close({tag}, {"div"} if tag != "div" and tag not in ("body", "html") else set())

    def handle_data(self, data):
        self.open[-1].children.append(data)


def parse(text):
    t = _Tree()
    t.feed(text)
    t.close()
    return t.root


def squeeze(text):
    return " ".join(text.split())


def item(li):
    """Name, label and description of one row such as `<li><span>Label</span> <code>name</code> - Description</li>`."""
    code, span = li.child("code"), li.child("span")
    after = li.children[li.children.index(code) + 1 :]
    about = squeeze("".join(c if isinstance(c, str) else c.text() for c in after))
    row = {"name": code.text().strip()}
    label = squeeze(span.text()) if span and li.children.index(span) < li.children.index(code) else ""
    about = re.sub(r"^[-–]\s*", "", about)
    if label:
        row["label"] = label
    if about and about != "-":
        row["about"] = about
    return row


def lists(div):
    """Rows of the list below a heading, in the order of the page."""
    holders = [div] + [c for c in div.nodes() if c.tag == "div" and c.attrs.get("id", "").startswith("mw-customcollapsible-")]
    return [item(li) for h in holders for ul in h.nodes() if ul.tag == "ul" for li in ul.nodes() if li.tag == "li" and li.child("code")]


def entries(page):
    """Every described parameter or group: its name, its own text without the list, and the rows of its list."""
    for div in page.walk():
        code = div.child("code") if div.tag == "div" and "id" in div.attrs else None
        if code is None or squeeze(code.text()) != div.attrs["id"]:
            continue
        own = [c if isinstance(c, str) else c.text() for c in div.children if isinstance(c, str) or c is not code and c.tag not in ("div", "ul", "span")]
        yield div.attrs["id"], "".join(own), lists(div)


def about(text):
    """The text behind a name, without the signs that lead to it or stand for a list that can be opened."""
    return re.sub(r"^(?:[-–⊞⊟]\s*)+", "", squeeze(text))


def inputs(page):
    """Number and description of each input that the page lists."""
    out = []
    for n in page.walk():
        spans = [c for c in n.nodes() if c.tag == "span" and (c.attrs.get("class") or "").startswith("parName")]
        for s in spans:
            m = re.match(r"Input (\d+):", s.text())
            if m:
                rest = n.children[n.children.index(s) + 1 :] if n.tag == "li" else []
                out.append((int(m[1]), about("".join(c if isinstance(c, str) else c.text() for c in rest))))
    return out


def summary(page):
    """First paragraph below the heading `Summary`."""
    for n in page.walk():
        nodes = n.nodes()
        at = next((i for i, c in enumerate(nodes) if c.tag == "h2" and squeeze(c.text()) == "Summary"), None)
        if at is not None:
            return next((t for t in (squeeze(c.text()) for c in nodes[at + 1 :] if c.tag == "p") if t), "")
    return ""
