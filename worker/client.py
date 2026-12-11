"""The only file that knows the words of the protocol (D69, D33):
    add <payload> -> ok <id>        take -> job <id> <payload> | empty        confirm <id> -> confirmed!
and every error is `error, reason: <reason>`."""
import socket

ERROR_PREFIX = "error, reason: "


class Rejected(Exception):
    """The server answered `error, reason: ...`. A normal answer, e.g. a confirm that came too late."""


class ProtocolError(Exception):
    """The connection closed, or the reply is not one the protocol has. The connection is no good."""


class QueueClient:
    def __init__(self, host="127.0.0.1", port=4747):
        self.sock = socket.create_connection((host, port))
        # makefile gives us readline() on a socket; a TCP stream has no line boundaries of its own
        self.lines = self.sock.makefile("rw", encoding="utf-8", newline="\n")

    def _ask(self, line):
        """Send one line, read one reply line. Raises Rejected for an `error` reply."""
        self.lines.write(line + "\n")
        self.lines.flush()
        reply = self.lines.readline()
        if not reply:
            raise ProtocolError("the server closed the connection")
        reply = reply.rstrip("\r\n")
        if reply.startswith(ERROR_PREFIX):
            raise Rejected(reply[len(ERROR_PREFIX):])
        return reply

    def add(self, payload):
        """Put a job in the queue. Returns its ID."""
        reply = self._ask(f"add {payload}")
        word, _, rest = reply.partition(" ")
        if word != "ok" or not rest.isdigit():
            raise ProtocolError(f"unexpected reply to add: {reply!r}")
        return int(rest)

    def take(self):
        """Ask for the oldest waiting job. Returns (id, payload), or None if nothing is waiting."""
        reply = self._ask("take")
        if reply == "empty":
            return None
        parts = reply.split(" ", 2)   # the payload may contain spaces, so split only twice
        if len(parts) != 3 or parts[0] != "job" or not parts[1].isdigit():
            raise ProtocolError(f"unexpected reply to take: {reply!r}")
        return int(parts[1]), parts[2]

    def confirm(self, job_id):
        """Say the job is done. Raises Rejected if the server won't have it (too late, unknown ID)."""
        reply = self._ask(f"confirm {job_id}")
        if reply != "confirmed!":
            raise ProtocolError(f"unexpected reply to confirm: {reply!r}")

    def close(self):
        self.lines.close()
        self.sock.close()
