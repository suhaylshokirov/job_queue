import socket
import threading
import unittest

from client import ProtocolError, QueueClient, Rejected


class FakeServer:
    """A server in a thread. For each line the client sends, it answers with the next scripted reply
    (None = close the connection without answering). It remembers the lines it received."""

    def __init__(self, replies):
        self.replies = list(replies)
        self.received = []
        self.listener = socket.socket()
        self.listener.bind(("127.0.0.1", 0))   # port 0: the system picks a free port
        self.listener.listen(1)
        self.port = self.listener.getsockname()[1]
        self.thread = threading.Thread(target=self._serve, daemon=True)
        self.thread.start()

    def _serve(self):
        conn, _ = self.listener.accept()
        with conn, conn.makefile("rw", encoding="utf-8", newline="\n") as lines:
            for reply in self.replies:
                line = lines.readline()
                if not line:
                    break
                self.received.append(line.rstrip("\n"))
                if reply is None:
                    break
                lines.write(reply + "\n")
                lines.flush()

    def close(self):
        self.listener.close()
        self.thread.join(timeout=2)


class QueueClientTest(unittest.TestCase):
    def start(self, *replies):
        server = FakeServer(replies)
        self.addCleanup(server.close)
        client = QueueClient("127.0.0.1", server.port)
        self.addCleanup(client.close)
        return server, client

    def test_add_sends_the_payload_and_returns_the_id(self):
        server, client = self.start("ok 7")
        self.assertEqual(client.add("hello world"), 7)
        self.assertEqual(server.received, ["add hello world"])

    def test_take_returns_id_and_payload(self):
        server, client = self.start("job 7 normalize_type")
        self.assertEqual(client.take(), (7, "normalize_type"))
        self.assertEqual(server.received, ["take"])

    def test_take_keeps_spaces_in_the_payload(self):
        _, client = self.start("job 12 do the thing now")
        self.assertEqual(client.take(), (12, "do the thing now"))

    def test_take_on_an_empty_queue_returns_none(self):
        _, client = self.start("empty")
        self.assertIsNone(client.take())

    def test_confirm_sends_the_id_and_returns_none(self):
        server, client = self.start("confirmed!")
        self.assertIsNone(client.confirm(7))
        self.assertEqual(server.received, ["confirm 7"])

    def test_a_rejected_confirm_raises_with_the_reason(self):
        _, client = self.start("error, reason: that job is expired and is waiting")
        with self.assertRaises(Rejected) as caught:
            client.confirm(7)
        self.assertEqual(str(caught.exception), "that job is expired and is waiting")

    def test_a_closed_connection_raises_protocol_error(self):
        _, client = self.start(None)
        with self.assertRaises(ProtocolError):
            client.take()

    def test_an_unknown_reply_raises_protocol_error(self):
        _, client = self.start("banana")
        with self.assertRaises(ProtocolError):
            client.take()

    def test_a_malformed_job_reply_raises_protocol_error(self):
        _, client = self.start("job seven x")
        with self.assertRaises(ProtocolError):
            client.take()


if __name__ == "__main__":
    unittest.main()
