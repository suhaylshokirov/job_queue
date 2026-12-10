mod protocol;
mod queue;

use protocol::{parse, Command, Reply};
use queue::Queue;
use std::io::{self, BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::time::Instant;

const ADDRESS: &str = "127.0.0.1:4747";

// Runs one command on the queue and says what happened.
// `now` comes from the caller, like in `Queue` (D7), so this can be tested without a socket.
fn execute(command: Command, queue: &mut Queue, now: Instant) -> Reply {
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
fn handle_client(stream: TcpStream, queue: &mut Queue) -> io::Result<()> {
    let reader = BufReader::new(&stream);
    let mut writer = &stream;

    for line in reader.lines() {
        let line = line?;

        // A bad command gets an error reply; the connection stays open (D33).
        let reply = match parse(&line) {
            Ok(command) => execute(command, queue, Instant::now()),
            Err(reason) => Reply::Error(reason),
        };

        writeln!(writer, "{}", reply.to_line())?;
    }

    // The loop ends when the client closes the connection (end of file).
    Ok(())
}

fn main() {
    let listener = TcpListener::bind(ADDRESS).expect("could not bind the server address");
    let mut queue = Queue::new();

    for stream in listener.incoming() {
        match stream {
            Ok(stream) => {
                if let Err(e) = handle_client(stream, &mut queue) {
                    eprintln!("client error: {e}");
                }
            }
            Err(e) => eprintln!("accept failed: {e}"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
}
