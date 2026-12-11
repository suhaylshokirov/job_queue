import sys

from db import connect
from tasks import TASKS, run_task


def main(argv):
    if len(argv) != 2:
        print("usage: run_task.py <name>")
        print("tasks:", ", ".join(TASKS))
        return 1
    name = argv[1]
    with connect() as conn:
        try:
            n = run_task(conn, name)
        except ValueError as e:
            print(e)
            print("tasks:", ", ".join(TASKS))
            return 1
    print(f"{name}: {n} rows")
    if n == 0:
        print("raw_titles is empty: run make db-load first")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
