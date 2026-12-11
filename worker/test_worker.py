import contextlib
import io
import unittest

from client import ProtocolError, Rejected
from db import connect, reset_clean
from load_raw import load_raw
from worker import run, work_once


class FakeClient:
    """Stands in for QueueClient. `answers` are what take() returns, in order: (id, payload) or None.
    An exception in the list is raised instead. confirm() is remembered, or raises `confirm_error`."""

    def __init__(self, answers, confirm_error=None):
        self.answers = list(answers)
        self.confirmed = []
        self.confirm_error = confirm_error

    def take(self):
        answer = self.answers.pop(0)
        if isinstance(answer, Exception):
            raise answer
        return answer

    def confirm(self, job_id):
        if self.confirm_error:
            raise self.confirm_error
        self.confirmed.append(job_id)


class StopLoop(Exception):
    """Raised by the fake sleep to get out of run() in a test."""


class WorkerTest(unittest.TestCase):
    def setUp(self):
        self.conn = connect("netflix_test")
        load_raw(self.conn)
        reset_clean(self.conn)
        self.addCleanup(self.conn.close)

    def count(self, column):
        return self.conn.execute(
            f"SELECT count(*) FROM titles WHERE {column} IS NOT NULL").fetchone()[0]

    def quiet(self, function, *args, **kwargs):
        """Call function with its printed lines thrown away; return (result, printed text)."""
        out = io.StringIO()
        with contextlib.redirect_stdout(out):
            result = function(*args, **kwargs)
        return result, out.getvalue()

    def test_a_good_job_runs_the_task_and_is_confirmed(self):
        client = FakeClient([(1, "normalize_type")])
        result, _ = self.quiet(work_once, client, self.conn)
        self.assertEqual(result, "done")
        self.assertEqual(client.confirmed, [1])
        self.assertEqual(self.count("type"), 50)

    def test_an_unknown_task_is_not_confirmed_and_does_not_crash(self):
        client = FakeClient([(2, "no_such_task")])
        result, printed = self.quiet(work_once, client, self.conn)
        self.assertEqual(result, "failed")
        self.assertEqual(client.confirmed, [])
        self.assertIn("FAILED", printed)

    def test_a_task_that_raises_is_not_confirmed(self):
        # a closed connection makes run_task raise a psycopg error
        self.conn.close()
        client = FakeClient([(3, "normalize_type")])
        result, _ = self.quiet(work_once, client, self.conn)
        self.assertEqual(result, "failed")
        self.assertEqual(client.confirmed, [])

    def test_a_late_confirm_is_reported_not_raised(self):
        client = FakeClient([(4, "normalize_type")],
                            confirm_error=Rejected("that job is expired and is waiting"))
        result, printed = self.quiet(work_once, client, self.conn)
        self.assertEqual(result, "late")
        self.assertIn("LATE", printed)

    def test_an_empty_queue_is_idle(self):
        client = FakeClient([None])
        result, _ = self.quiet(work_once, client, self.conn)
        self.assertEqual(result, "idle")

    def test_a_broken_connection_is_not_swallowed(self):
        client = FakeClient([ProtocolError("the server closed the connection")])
        with self.assertRaises(ProtocolError):
            self.quiet(work_once, client, self.conn)

    def test_drain_stops_when_the_queue_is_empty_and_never_sleeps(self):
        client = FakeClient([(1, "normalize_type"), (2, "parse_dates"), None])
        sleeps = []
        self.quiet(run, client, self.conn, drain=True, sleep=sleeps.append)
        self.assertEqual(client.confirmed, [1, 2])
        self.assertEqual(sleeps, [])

    def test_without_drain_an_empty_queue_waits_one_second(self):
        client = FakeClient([None])

        def stop(seconds):
            self.assertEqual(seconds, 1)
            raise StopLoop

        with self.assertRaises(StopLoop):
            self.quiet(run, client, self.conn, drain=False, sleep=stop)

    def test_idle_is_printed_once_per_empty_stretch(self):
        client = FakeClient([None, None, None, (5, "normalize_type"), None])
        calls = []

        def sleep(seconds):
            calls.append(seconds)
            if len(calls) == 4:
                raise StopLoop

        out = io.StringIO()
        with contextlib.redirect_stdout(out), self.assertRaises(StopLoop):
            run(client, self.conn, drain=False, sleep=sleep)
        # three empty answers = one IDLE line, then a job, then a second empty stretch = one more
        self.assertEqual(out.getvalue().count("IDLE"), 2)


if __name__ == "__main__":
    unittest.main()
