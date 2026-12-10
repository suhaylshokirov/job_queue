mod protocol;
mod queue;

use queue::Queue;
use std::io::{self, BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};

// Where the server listens (D34). Port 4747: not a well-known service, not in the OS's
// outgoing-connection range (49152 and up).
const ADDRESS: &str = "127.0.0.1:4747";

// Serves one client until it disconnects or an I/O error happens.
// For now it just echoes every line back; the parser comes in step 17.
fn handle_client(stream: TcpStream, _queue: &mut Queue) -> io::Result<()> {
    let reader = BufReader::new(&stream);
    let mut writer = &stream;

    for line in reader.lines() {
        let line = line?;
        writeln!(writer, "{}", line)?;
    }

    // The loop ends when the client closes the connection (end of file).
    Ok(())
}

fn main() {
    let listener = TcpListener::bind(ADDRESS).expect("cannot bind the server address");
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
