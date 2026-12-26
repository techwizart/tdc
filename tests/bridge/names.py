"""Prints the full name of every test in the given modules, classes or tests, the slowest first. Fails if one of them cannot be imported."""
import sys
import unittest

# They take as long as many others together, so no processor should wait for them at the end. Only the order depends on this.
SLOW = ("test_conformance.", "test_controls.", "test_access.")


def names(suite):
    for t in suite:
        yield from names(t) if isinstance(t, unittest.TestSuite) else [t.id()]


if __name__ == "__main__":
    loader = unittest.TestLoader()
    found = list(names(loader.loadTestsFromNames(sys.argv[1:])))
    if loader.errors or not found:
        sys.exit("\n".join(loader.errors) or "no tests")
    print("\n".join(sorted(found, key=lambda n: not n.startswith(SLOW))))
