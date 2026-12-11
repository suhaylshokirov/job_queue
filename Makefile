# Shortcuts for running and testing the job queue by hand. Type `make` to see them all.
# Every command runs from the project folder, so the server keeps its jobs in ./logs/queue.

SERVER  := ./target/debug/job_queue
QUEUE   := logs/queue
ADDRESS := 127.0.0.1 4747

.PHONY: help build server fresh client crash status job tmp damage repair clean-logs test try restart check venv db-setup db-load

help: ## list every shortcut
	@grep -E '^[a-z-]+:.*## ' Makefile | awk -F':.*## ' '{printf "  make %-12s %s\n", $$1, $$2}'

# ----- running -----

build: ## compile the server
	cargo build

server: build ## start the server (keeps the jobs already in logs/)
	$(SERVER)

fresh: build clean-logs ## delete every saved job, then start the server
	$(SERVER)

client: ## connect to the server and type commands (Ctrl+C to leave)
	nc $(ADDRESS)

crash: ## kill the server like a crash: kill -9, no chance to save or tidy up
	pkill -9 -x job_queue || echo "no server running"

# ----- looking at the saved jobs -----

status: ## show which jobs are in each folder
	@for folder in waiting taken done dead; do \
	  printf '%-8s %s\n' "$$folder:" "$$(ls $(QUEUE)/$$folder 2>/dev/null | tr '\n' ' ')"; \
	done

job: ## show one job's file, e.g. make job ID=2
	@test -n "$(ID)" || { echo "usage: make job ID=2"; exit 1; }
	@cat $(QUEUE)/*/job_$(ID).log 2>/dev/null || echo "no job $(ID) in $(QUEUE)"

# ----- faking what a crash can leave behind (run these while the server is stopped) -----

tmp: ## leave a half-written job_9.tmp, as if the server died mid-write
	@mkdir -p $(QUEUE)/waiting
	printf 'id=9\npay' > $(QUEUE)/waiting/job_9.tmp

damage: ## put a broken job_99.log in waiting/: the server must refuse to start
	@mkdir -p $(QUEUE)/waiting
	printf 'bogus\n' > $(QUEUE)/waiting/job_99.log

repair: ## remove the broken job_99.log again
	rm -f $(QUEUE)/waiting/job_99.log

clean-logs: ## delete every saved job (the whole logs/ folder)
	rm -rf logs

# ----- automatic tests -----

test: ## run the unit tests
	cargo test

try: ## end-to-end check over TCP (about 24 seconds)
	./scripts/try.sh

restart: ## end-to-end kill -9 and restart check
	./scripts/restart.sh

check: test try restart ## everything above, in order

# ----- the Netflix cleaning demo (Python worker + PostgreSQL) -----

venv: ## create .venv and install psycopg and pandas
	python3 -m venv .venv
	.venv/bin/pip install -r worker/requirements.txt

db-setup: ## create the databases netflix and netflix_test (safe to repeat)
	createdb netflix || true
	createdb netflix_test || true

db-load: ## copy data/netflix_titles.csv into raw_titles (safe to repeat)
	.venv/bin/python worker/load_raw.py
