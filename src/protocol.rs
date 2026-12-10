#[derive(Debug, PartialEq)]
pub enum Command {
    Add(String),
    Take,
    Confirm(u64),
}

#[derive(Debug, PartialEq)]
pub enum Reply {
    Added(u64),
    Job(u64, String),
    Empty,
    Confirmed,
    Error(String),
}

impl Reply {
    pub fn to_line(&self) -> String {
        match self {
            Reply::Added(id) => format!("ok {}", id),
            Reply::Job(id, payload) => format!("job {} {}", id, payload),
            Reply::Empty => String::from("empty, invalid command!"),
            Reply::Confirmed => String::from("confirmed!"),
            Reply::Error(reason) => format!("error, reason: {}", reason),
        }
    }
}

pub fn parse(line: &str) -> Result<Command, String> {
    let (command_key, rest) = line.split_once(" ").unwrap_or((line, ""));

    match command_key {
        "add" => {
            if rest.is_empty() {
                Err("Invalid payload!".to_string())
            } else {
                Ok(Command::Add(rest.to_string()))
            }
        },

        "take" => {
            if !rest.is_empty() {
                Err("take does NOT take any arguments!".to_string())
            } else {
                Ok(Command::Take)
            }
        },

        "confirm" => match rest.parse::<u64>() {
            Ok(id) => Ok(Command::Confirm(id)),
            Err(_) => Err("confirm needs an ID!".to_string()),
        },
        "" => Err("Empty command!".to_string()),
        _ => Err("Invalid or unknown command!".to_string()),
    }

}


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn check_parse_add() {
        assert_eq!(parse("add send email"), Ok(Command::Add(String::from("send email"))));
    }

    #[test]
    fn check_parse_take() {
        assert_eq!(parse("take"), Ok(Command::Take));
    }

    #[test]
    fn check_parse_confirm() {
        assert_eq!(parse("confirm 7"), Ok(Command::Confirm(7)));
    }

    #[test]
    fn check_parse_add_without_payload() {
        assert_eq!(parse("add"), Err(String::from("Invalid payload!")));
        assert_eq!(parse("add "), Err(String::from("Invalid payload!")));
    }

    #[test]
    fn check_parse_take_with_extra_text() {
        assert_eq!(parse("take 3"), Err(String::from("take does NOT take any arguments!")));
    }

    #[test]
    fn check_parse_confirm_with_bad_id() {
        assert_eq!(parse("confirm"), Err(String::from("confirm needs an ID!")));
        assert_eq!(parse("confirm abc"), Err(String::from("confirm needs an ID!")));
        assert_eq!(parse("confirm -1"), Err(String::from("confirm needs an ID!")));
        assert_eq!(parse("confirm 1 2"), Err(String::from("confirm needs an ID!")));
    }

    #[test]
    fn check_parse_empty_and_unknown() {
        assert_eq!(parse(""), Err(String::from("Empty command!")));
        assert_eq!(parse("delete 1"), Err(String::from("Invalid or unknown command!")));
    }

    #[test]
    fn check_commands_are_case_sensitive() {
        assert_eq!(parse("TAKE"), Err(String::from("Invalid or unknown command!")));
    }

    #[test]
    fn check_payload_keeps_inner_spaces() {
        assert_eq!(parse("add  a  b"), Ok(Command::Add(String::from(" a  b"))));
    }

    #[test]
    fn check_reply_lines() {
        assert_eq!(Reply::Added(5).to_line(), "ok 5");
        assert_eq!(Reply::Job(5, String::from("send email")).to_line(), "job 5 send email");
        assert_eq!(Reply::Empty.to_line(), "empty, invalid command!");
        assert_eq!(Reply::Confirmed.to_line(), "confirmed!");
        assert_eq!(Reply::Error("not taken".to_string()).to_line(), "error, reason: not taken");
    }
}