mod monitor;
mod protocol;
mod queue;
mod storage;

use protocol::{parse, Command, Reply};
use monitor::Monitor;
use queue::Queue;
use storage::Storage;
use std::io::{self, BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::time::Instant;

const ADDRESS: &str = "127.0.0.1:4747";
const LOG_DIR: &str = "logs/queue"; // in the folder the server is started from (D34, D47)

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
            } else if queue.is_expired(id) {
                Reply::Error(String::from("that job is expired and is waiting"))
            } else {
                Reply::Error(String::from("that job is not taken"))
            }
        }
    }
}

// Serves one client until it disconnects or an I/O error happens (D15, D16).
fn handle_client(
    stream: TcpStream,
    queue: &mut Queue,
    storage: &mut Storage,
    monitor: &mut Monitor,
) -> io::Result<()> {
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
        // the queue in memory has changed but the folders have not. Carrying on would make
        // the two disagree for good, so stop the server; a restart reads the folders (D43).
        let changes = queue.drain_changes();
        if let Err(e) = storage.append(&changes) {
            eprintln!("cannot save to {LOG_DIR}: {e}; stopping the server");
            std::process::exit(1);
        }

        // Show what changed, only now that it is saved: the terminal never shows anything
        // the disk doesn't have (D54).
        let now = storage::now_secs();
        for change in &changes {
            println!("{}", monitor.record(change, now));
        }

        writeln!(writer, "{}", reply.to_line())?;
    }
}

// Reads the queue's folders back and rebuilds the queue from them (D51), plus the monitor
// that counts from the same starting point (D54).
fn restore(dir: &str, now: Instant) -> Result<(Queue, Monitor), String> {
    let loaded = storage::load(dir).map_err(|e| e.to_string())?;
    // the monitor first: Queue::restore takes the lists by value, so they're gone after it
    let monitor = Monitor::from_loaded(&loaded);
    let queue = Queue::restore(loaded.waiting, loaded.taken, loaded.dead, loaded.next_id, now);
    Ok((queue, monitor))
}

fn main() {
    // Rebuild the queue from the folders before anyone can connect (D51).
    let (mut queue, mut monitor) = match restore(LOG_DIR, Instant::now()) {
        Ok(restored) => restored,
        Err(reason) => {
            eprintln!("cannot read {LOG_DIR}: {reason}; not starting");
            std::process::exit(1);
        }
    };
    let mut storage = Storage::open(LOG_DIR).expect("could not open the queue folder");
    println!("loaded {LOG_DIR}: {}", monitor.counts());

    let listener = TcpListener::bind(ADDRESS).expect("could not bind the server address");
    println!("listening on {ADDRESS}");

    for stream in listener.incoming() {
        match stream {
            Ok(stream) => {
                // who connected, e.g. 127.0.0.1:53412; "?" if the system can't tell us
                let client = match stream.peer_addr() {
                    Ok(address) => address.to_string(),
                    Err(_) => String::from("?"),
                };
                println!("client {client} connected");
                if let Err(e) = handle_client(stream, &mut queue, &mut storage, &mut monitor) {
                    eprintln!("client error: {e}");
                }
                println!("client {client} disconnected");
            }
            Err(e) => eprintln!("accept failed: {e}"),
        }
    }

}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;
    use std::net::Shutdown;
    use std::collections::HashMap;
    use std::time::Duration;

    // A monitor with nothing counted yet, for tests that don't look at it.
    fn fresh_monitor() -> Monitor {
        Monitor::new(0, 0, 0, 0, HashMap::new())
    }

    // Runs handle_client against a real loopback socket. The client sends `input`,
    // closes its sending side, and we return everything the server replied.
    fn talk(input: &str, queue: &mut Queue, storage: &mut Storage, monitor: &mut Monitor) -> String {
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
        handle_client(stream, queue, storage, monitor).unwrap();
        client.join().unwrap()
    }

    #[test]
    fn check_handle_client_answers_every_line() {
        let mut queue = Queue::new();
        let mut storage = Storage::open(&storage::temp_dir("answers")).unwrap();

        assert_eq!(talk("add a\ntake\n", &mut queue, &mut storage, &mut fresh_monitor()), "ok 1\njob 1 a\n");
    }

    #[test]
    fn check_handle_client_saves_changes_to_the_folders() {
        let dir = storage::temp_dir("saves_changes");
        let mut queue = Queue::new();
        let mut storage = Storage::open(&dir).unwrap();

        // the bad line and the failed confirm change nothing, so they move no file
        talk("add resize cat.png\ntake\nbogus\nconfirm 9\nconfirm 1\n", &mut queue, &mut storage, &mut fresh_monitor());

        let folder = std::path::Path::new(&dir);
        assert!(folder.join("done/job_1.log").exists());
        assert_eq!(std::fs::read_dir(folder.join("waiting")).unwrap().count(), 0);
        assert_eq!(std::fs::read_dir(folder.join("taken")).unwrap().count(), 0);
    }

    #[test]
    fn check_handle_client_drops_a_half_sent_line() {
        let mut queue = Queue::new();
        let mut storage = Storage::open(&storage::temp_dir("half_sent")).unwrap();

        // the last line has no newline: the client vanished mid-sentence (D16)
        assert_eq!(talk("add a\nadd ghost", &mut queue, &mut storage, &mut fresh_monitor()), "ok 1\n");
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
            Reply::Error(String::from("that job is expired and is waiting"))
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

    // Writes one job file by hand, the way a crash may have left it.
    fn put(dir: &str, file: &str, text: &str) {
        let path = std::path::Path::new(dir).join(file);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    #[test]
    fn check_restore_gives_back_the_state_after_a_restart() {
        let dir = storage::temp_dir("restart");
        let mut queue = Queue::new();
        let mut storage = Storage::open(&dir).unwrap();
        talk("add first\nadd second job\ntake\nconfirm 1\ntake\nadd third\n", &mut queue, &mut storage, &mut fresh_monitor());

        let (mut restored, monitor) = restore(&dir, Instant::now()).unwrap();
        assert_eq!(monitor.counts(), "waiting 1 | taken 1 | done 1 | dead 0");

        // job 1 is done, job 2 is still taken, job 3 is waiting, and the next ID is 4
        let now = Instant::now();
        assert_eq!(execute(Command::Take, &mut restored, now), Reply::Job(3, String::from("third")));
        assert_eq!(execute(Command::Confirm(2), &mut restored, now), Reply::Confirmed);
        assert_eq!(execute(Command::Add(String::from("new")), &mut restored, now), Reply::Added(4));
    }

    #[test]
    fn check_restore_survives_a_kill_between_any_two_steps() {
        let now = Instant::now();

        // Take moved job 2 to taken/ but was killed before updating tries and taken=
        let dir = storage::temp_dir("kill_take");
        put(&dir, "taken/job_2.log", "id=2\npayload=b\ntries=0\ncreated=1\nqueued=1\ntaken=\nconfirmed=\n");
        let (mut queue, _) = restore(&dir, now).unwrap();
        assert_eq!(execute(Command::Confirm(2), &mut queue, now), Reply::Confirmed);

        // Confirm moved job 1 to done/ but was killed before writing confirmed=
        let dir = storage::temp_dir("kill_confirm");
        put(&dir, "done/job_1.log", "id=1\npayload=a\ntries=1\ncreated=1\nqueued=1\ntaken=2\nconfirmed=\n");
        let (mut queue, _) = restore(&dir, now).unwrap();
        assert_eq!(execute(Command::Add(String::from("x")), &mut queue, now), Reply::Added(2));

        // Retry moved job 1 back to waiting/ but was killed before updating queued=
        let dir = storage::temp_dir("kill_retry");
        put(&dir, "waiting/job_1.log", "id=1\npayload=a\ntries=1\ncreated=1\nqueued=1\ntaken=2\nconfirmed=\n");
        let (mut queue, _) = restore(&dir, now).unwrap();
        assert_eq!(execute(Command::Take, &mut queue, now), Reply::Job(1, String::from("a")));

        // Add was killed while writing job_3.tmp, before the rename: job 3 never existed
        let dir = storage::temp_dir("kill_add");
        put(&dir, "waiting/job_3.tmp", "id=3\npay");
        let (mut queue, _) = restore(&dir, now).unwrap();
        assert_eq!(execute(Command::Take, &mut queue, now), Reply::Empty);
        assert!(!std::path::Path::new(&dir).join("waiting/job_3.tmp").exists());
    }

    #[test]
    fn check_restore_refuses_a_damaged_folder() {
        let dir = storage::temp_dir("restore_damaged");
        put(&dir, "waiting/job_1.log", "bogus\n");

        let error = restore(&dir, Instant::now()).err().unwrap();

        assert!(error.contains("job_1.log"), "got: {error}");
    }

    #[test]
    fn check_handle_client_feeds_the_monitor_only_saved_changes() {
        let dir = storage::temp_dir("monitor");
        let mut queue = Queue::new();
        let mut storage = Storage::open(&dir).unwrap();
        let mut monitor = fresh_monitor();

        // the bad line and the failed confirm change nothing, so they print nothing
        talk("add a\nadd b\ntake\nbogus\nconfirm 9\nconfirm 1\n", &mut queue, &mut storage, &mut monitor);

        assert_eq!(monitor.counts(), "waiting 1 | taken 0 | done 1 | dead 0");
    }
}
