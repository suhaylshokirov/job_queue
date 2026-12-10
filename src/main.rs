mod protocol;
mod queue;
mod storage;

use protocol::{parse, Command, Reply};
use queue::Queue;
use storage::Storage;
use std::io::{self, BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::time::Instant;

const ADDRESS: &str = "127.0.0.1:4747";
const LOG_FILE: &str = "jobs.log"; // in the folder the server is started from (D34)

fn execute(command: Command, queue: &mut Queue, now: Instant) -> Reply {
    // Move expired jobs back first, so every command sees an up-to-date queue (D4).
    queue.expire(now);

    match command {
        Command::Add(payload) => Reply::Added(queue.add(payload)),
        Command::Take => match queue.take(now) {
            Some((id, payload)) => Reply::Job(id, payload),
            None => Reply::Empty,
        },
        Command::Confirm(id) => {
            if queue.confirm(id) {
                Reply::Confirmed
            } else {
                Reply::Error(String::from("that job is not taken"))
            }
        }
    }
}

// Serves one client until it disconnects or an I/O error happens (D15, D16).
fn handle_client(stream: TcpStream, queue: &mut Queue, storage: &mut Storage) -> io::Result<()> {
    let mut reader = BufReader::new(&stream);
    let mut writer = &stream;
    let mut line = String::new();

    loop {
        line.clear(); // read_line appends, so empty the buffer for each new line

        // Ok(0) means the client closed the connection.
        if reader.read_line(&mut line)? == 0 {
            return Ok(());
        }

        // No newline at the end: the client vanished mid-line. Throw it away, never run it (D16).
        let Some(text) = line.strip_suffix('\n') else {
            return Ok(());
        };
        let text = text.strip_suffix('\r').unwrap_or(text); // accept "\r\n" like lines() did

        // A bad command gets an error reply; the connection stays open (D33).
        let reply = match parse(text) {
            Ok(command) => execute(command, queue, Instant::now()),
            Err(reason) => Reply::Error(reason),
        };

        // Save what changed before replying: a reply is a promise (D14). If the save fails,
        // the queue in memory has changed but the log has not. Carrying on would make the
        // two disagree for good, so stop the server; a restart replays the log (D43).
        if let Err(e) = storage.append(&queue.drain_changes()) {
            eprintln!("cannot save to {LOG_FILE}: {e}; stopping the server");
            std::process::exit(1);
        }

        writeln!(writer, "{}", reply.to_line())?;
    }
}

// Reads the log and replays it into a queue (D19, D20, D23).
fn restore(path: &str, now: Instant) -> Result<Queue, String> {
    let changes = storage::load(path).map_err(|e| e.to_string())?;
    Queue::replay(changes, now)
}

fn main() {
    // Rebuild the queue from the log before anyone can connect (D17).
    let mut queue = match restore(LOG_FILE, Instant::now()) {
        Ok(queue) => queue,
        Err(reason) => {
            eprintln!("cannot read {LOG_FILE}: {reason}; not starting");
            std::process::exit(1);
        }
    };
    let mut storage = Storage::open(LOG_FILE).expect("could not open jobs.log");
    let listener = TcpListener::bind(ADDRESS).expect("could not bind the server address");

    for stream in listener.incoming() {
        match stream {
            Ok(stream) => match handle_client(stream, &mut queue, &mut storage) {
                Ok(()) => {}
                Err(e) => eprintln!("client error: {e}"),
            },
            Err(e) => eprintln!("accept failed: {e}"),
        }
    }

}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;
    use std::net::Shutdown;
    use std::time::Duration;

    // Runs handle_client against a real loopback socket. The client sends `input`,
    // closes its sending side, and we return everything the server replied.
    fn talk(input: &str, queue: &mut Queue, storage: &mut Storage) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap(); // port 0: the OS picks a free one
        let address = listener.local_addr().unwrap();
        let input = String::from(input);

        let client = std::thread::spawn(move || {
            let mut stream = TcpStream::connect(address).unwrap();
            stream.write_all(input.as_bytes()).unwrap();
            stream.shutdown(Shutdown::Write).unwrap();
            let mut replies = String::new();
            stream.read_to_string(&mut replies).unwrap();
            replies
        });

        let (stream, _) = listener.accept().unwrap();
        handle_client(stream, queue, storage).unwrap();
        client.join().unwrap()
    }

    #[test]
    fn check_handle_client_answers_every_line() {
        let mut queue = Queue::new();
        let mut storage = Storage::open(&storage::temp_log("answers")).unwrap();

        assert_eq!(talk("add a\ntake\n", &mut queue, &mut storage), "ok 1\njob 1 a\n");
    }

    #[test]
    fn check_handle_client_saves_changes_to_the_log() {
        let path = storage::temp_log("saves_changes");
        let mut queue = Queue::new();
        let mut storage = Storage::open(&path).unwrap();

        // the bad line and the failed confirm change nothing, so they leave no line
        talk("add resize cat.png\ntake\nbogus\nconfirm 9\nconfirm 1\n", &mut queue, &mut storage);

        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            "add 1 resize cat.png\ntake 1\nconfirm 1\n"
        );
    }

    #[test]
    fn check_handle_client_drops_a_half_sent_line() {
        let mut queue = Queue::new();
        let mut storage = Storage::open(&storage::temp_log("half_sent")).unwrap();

        // the last line has no newline: the client vanished mid-sentence (D16)
        assert_eq!(talk("add a\nadd ghost", &mut queue, &mut storage), "ok 1\n");
        // only job 1 exists; "ghost" was never added
        let now = Instant::now();
        assert_eq!(execute(Command::Take, &mut queue, now), Reply::Job(1, String::from("a")));
        assert_eq!(execute(Command::Take, &mut queue, now), Reply::Empty);
    }

    #[test]
    fn check_execute_add_then_take() {
        let mut queue = Queue::new();
        let now = Instant::now();

        assert_eq!(
            execute(Command::Add(String::from("send email")), &mut queue, now),
            Reply::Added(1)
        );
        assert_eq!(
            execute(Command::Take, &mut queue, now),
            Reply::Job(1, String::from("send email"))
        );
    }

    #[test]
    fn check_execute_take_from_empty_queue() {
        let mut queue = Queue::new();

        assert_eq!(execute(Command::Take, &mut queue, Instant::now()), Reply::Empty);
    }

    #[test]
    fn check_execute_expires_before_running_the_command() {
        let mut queue = Queue::new();
        let now = Instant::now();
        let later = now + Duration::from_secs(60); // far past the time limit

        execute(Command::Add(String::from("slow job")), &mut queue, now);
        execute(Command::Take, &mut queue, now);

        // job 1 is taken but nobody confirmed it; a minute later it is back in waiting
        assert_eq!(
            execute(Command::Take, &mut queue, later),
            Reply::Job(1, String::from("slow job"))
        );
    }

    #[test]
    fn check_execute_confirm_after_expiry_fails() {
        let mut queue = Queue::new();
        let now = Instant::now();
        let later = now + Duration::from_secs(60);

        execute(Command::Add(String::from("slow job")), &mut queue, now);
        execute(Command::Take, &mut queue, now);

        // too late: the job already went back to waiting
        assert_eq!(
            execute(Command::Confirm(1), &mut queue, later),
            Reply::Error(String::from("that job is not taken"))
        );
    }

    #[test]
    fn check_execute_confirm() {
        let mut queue = Queue::new();
        let now = Instant::now();

        execute(Command::Add(String::from("job")), &mut queue, now);
        execute(Command::Take, &mut queue, now);

        assert_eq!(execute(Command::Confirm(1), &mut queue, now), Reply::Confirmed);
        // confirming twice: the job is already gone
        assert_eq!(
            execute(Command::Confirm(1), &mut queue, now),
            Reply::Error(String::from("that job is not taken"))
        );
    }

    #[test]
    fn check_restore_rebuilds_the_queue_from_the_log() {
        let path = storage::temp_log("restore");
        std::fs::write(&path, "add 1 first\nadd 2 second\ntake 1\nconfirm 1\nadd 3 third\n").unwrap();

        let mut queue = restore(&path, Instant::now()).unwrap();

        // job 1 is done; 2 and 3 are still waiting, in order; the next ID is 4
        let now = Instant::now();
        assert_eq!(execute(Command::Take, &mut queue, now), Reply::Job(2, String::from("second")));
        assert_eq!(execute(Command::Take, &mut queue, now), Reply::Job(3, String::from("third")));
        assert_eq!(execute(Command::Add(String::from("new")), &mut queue, now), Reply::Added(4));
    }

    #[test]
    fn check_restore_does_not_write_the_replayed_changes_again() {
        let path = storage::temp_log("restore_no_rewrite");
        std::fs::write(&path, "add 1 job\ntake 1\n").unwrap();
        let mut queue = restore(&path, Instant::now()).unwrap();
        let mut storage = Storage::open(&path).unwrap();

        talk("add another\n", &mut queue, &mut storage);

        // only the new line was added; the old lines are not doubled
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            "add 1 job\ntake 1\nadd 2 another\n"
        );
    }

    #[test]
    fn check_restore_survives_a_kill_at_any_byte_of_the_log() {
        // A real log, written by the real command path.
        let path = storage::temp_log("kill_any_byte");
        let mut queue = Queue::new();
        let mut storage = Storage::open(&path).unwrap();
        talk("add first\nadd second job\ntake\nconfirm 1\ntake\nadd third\n", &mut queue, &mut storage);
        let log = std::fs::read_to_string(&path).unwrap();

        // A kill can stop the file after any byte. Every such file must start the server.
        let cut_path = storage::temp_log("kill_any_byte_cut");
        for length in 0..=log.len() {
            std::fs::write(&cut_path, &log[..length]).unwrap();
            assert!(restore(&cut_path, Instant::now()).is_ok(), "log cut at byte {}", length);
        }

        // The whole file gives back the whole state: job 2 taken, job 3 waiting, next ID 4.
        let mut restored = restore(&path, Instant::now()).unwrap();
        let now = Instant::now();
        assert_eq!(execute(Command::Take, &mut restored, now), Reply::Job(3, String::from("third")));
        assert_eq!(execute(Command::Confirm(2), &mut restored, now), Reply::Confirmed);
        assert_eq!(execute(Command::Add(String::from("new")), &mut restored, now), Reply::Added(4));
    }

    #[test]
    fn check_restore_refuses_a_damaged_log() {
        let path = storage::temp_log("restore_damaged");
        std::fs::write(&path, "add 1 job\nconfirm 1\n").unwrap(); // job 1 was never taken

        assert!(restore(&path, Instant::now()).is_err());
    }
}
