"""Hands work from transport threads to the TouchDesigner main thread. Only plain data crosses."""
import collections
import threading
import time


class Busy(Exception):
    """The queue is full. Nothing was accepted."""


class Expired(Exception):
    """The deadline passed. `started` tells whether the main thread had begun."""

    def __init__(self, started):
        super().__init__("started" if started else "not started")
        self.started = started


PENDING, RUNNING, DONE, CANCELED = range(4)


class _Job:
    __slots__ = ("work", "state", "event", "value", "error", "deadline")

    def __init__(self, work, deadline):
        self.work, self.deadline = work, deadline
        self.state, self.event, self.value, self.error = PENDING, threading.Event(), None, None


class Dispatcher:
    def __init__(self, size, is_main):
        self._size, self._is_main = size, is_main
        self._jobs, self._lock = collections.deque(), threading.Lock()
        self._pumping = self.closed = False
        self.last_pump = None
        self.pumps = self.executed = self.expired = 0

    def submit(self, work, timeout):
        """Called by workers. Returns the result, or raises Busy, Expired or what `work` raised."""
        job = _Job(work, time.monotonic() + timeout)
        with self._lock:
            self._jobs = collections.deque(j for j in self._jobs if j.state == PENDING)
            if self.closed or len(self._jobs) >= self._size:
                raise Busy()
            self._jobs.append(job)
        if not job.event.wait(timeout):
            with self._lock:
                if job.state == PENDING:
                    # From here on the main thread cannot start it any more.
                    job.state = CANCELED
                    self.expired += 1
                    raise Expired(False)
                if job.state == RUNNING:
                    raise Expired(True)
        if job.error is not None:
            raise job.error
        return job.value

    def pump(self, budget=0.01):
        """Called on the main thread, once per frame. Does nothing when it is entered again from inside a job."""
        if not self._is_main():
            raise RuntimeError("the dispatcher runs on the main thread only")
        if self._pumping or self.closed:
            return 0
        self._pumping, n, end = True, 0, time.monotonic() + budget
        self.last_pump = time.monotonic()
        self.pumps += 1
        try:
            while True:
                with self._lock:
                    if not self._jobs:
                        return n
                    job = self._jobs.popleft()
                    if job.state != PENDING:
                        continue
                    if time.monotonic() >= job.deadline:
                        job.state, job.error = CANCELED, Expired(False)
                        self.expired += 1
                        job.event.set()
                        continue
                    job.state = RUNNING
                try:
                    job.value = job.work()
                except Exception as e:  # noqa: BLE001 - handed to the worker that waits for it
                    job.error = e
                with self._lock:
                    job.state, job.work = DONE, None
                    self.executed += 1
                job.event.set()
                n += 1
                if time.monotonic() >= end:
                    return n
        finally:
            self._pumping = False

    def close(self):
        """Cancels everything that has not started."""
        with self._lock:
            self.closed = True
            for job in self._jobs:
                if job.state == PENDING:
                    job.state, job.error = CANCELED, Expired(False)
                    job.event.set()
            self._jobs.clear()

    def health(self):
        age = None if self.last_pump is None else int((time.monotonic() - self.last_pump) * 1000)
        return {"last_pump_ms": age, "pumps": self.pumps, "waiting": len(self._jobs), "executed": self.executed, "expired": self.expired}
