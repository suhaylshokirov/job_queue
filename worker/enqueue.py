"""Put jobs in the queue. With no arguments: one job per cleaning task.

    python worker/enqueue.py                      # the 7 tasks
    python worker/enqueue.py parse_dates foo      # exactly these payloads ("foo" will fail on purpose)
"""
import sys

from client import QueueClient
from tasks import TASKS


def main(argv):
    payloads = argv[1:] or list(TASKS)
    client = QueueClient()
    try:
        for payload in payloads:
            print(f"{payload}: ok {client.add(payload)}")
    finally:
        client.close()
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
