use std::env;
use std::io::{self, Write};
use std::process::ExitCode;

use atlasterm_core::api::cli::ProcessEnv;
use atlasterm_core::api::offline::NOT_RUNNING_MESSAGE;
use atlasterm_core::api::{
    run_offline, ApiRequest, ApiResponse, CliCommand, CliOutputFormatter, CliParser, RequestId,
};
use atlasterm_win::pipe_client::{PipeClient, PipeClientError};

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();

    if args.len() == 1 && matches!(args[0].as_str(), "-V" | "--version" | "version") {
        println!("atlas {}", atlasterm_core::VERSION);
        return ExitCode::SUCCESS;
    }

    let command = match CliParser::parse(&args, &ProcessEnv) {
        Ok(cmd) => cmd,
        Err(err) if err.is_help => {
            println!("{}", err.message);
            return ExitCode::SUCCESS;
        }
        Err(err) => {
            eprintln!("{}", err.message);
            return ExitCode::from(2);
        }
    };

    let pipe_path = atlasterm_win::default_pipe_path();
    let mut client = match PipeClient::connect(&pipe_path) {
        Ok(client) => client,
        Err(PipeClientError::NotRunning(_)) => return run_offline_cli(&command),
        Err(PipeClientError::Io(msg)) => {
            eprintln!("error: io_error: {msg}");
            return ExitCode::from(1);
        }
    };

    let request = ApiRequest {
        id: RequestId::Int(1),
        method: command.method.clone(),
        params: command.params.clone(),
    };

    if command.is_subscription {
        let mut stdout = io::stdout().lock();
        match client.stream_events(&request, |line| {
            let _ = writeln!(stdout, "{line}");
            let _ = stdout.flush();
        }) {
            Ok(resp) if resp.ok => ExitCode::SUCCESS,
            Ok(resp) => {
                print_api_error(&resp);
                ExitCode::from(1)
            }
            Err(PipeClientError::NotRunning(_)) => {
                eprintln!("{NOT_RUNNING_MESSAGE}");
                ExitCode::from(3)
            }
            Err(PipeClientError::Io(msg)) => {
                eprintln!("error: io_error: {msg}");
                ExitCode::from(1)
            }
        }
    } else {
        match client.send_request(&request) {
            Ok(resp) if resp.ok => {
                let output = CliOutputFormatter::format(&resp, &command);
                if !output.is_empty() {
                    println!("{output}");
                }
                ExitCode::SUCCESS
            }
            Ok(resp) => {
                print_api_error(&resp);
                ExitCode::from(1)
            }
            Err(PipeClientError::NotRunning(_)) => run_offline_cli(&command),
            Err(PipeClientError::Io(msg)) => {
                eprintln!("error: io_error: {msg}");
                ExitCode::from(1)
            }
        }
    }
}

fn run_offline_cli(command: &CliCommand) -> ExitCode {
    let dir = atlasterm_win::data_dir();
    let db_path = dir.join("sessions.db");
    let session_json_path = dir.join("session.json");
    let (code, output) = run_offline(command, &db_path, &session_json_path);
    if !output.is_empty() {
        if code == 0 {
            println!("{output}");
        } else {
            eprintln!("{output}");
        }
    }
    ExitCode::from(code.clamp(0, 255) as u8)
}

fn print_api_error(resp: &ApiResponse) {
    if let Some(err) = &resp.error {
        eprintln!("{}", CliOutputFormatter::format_error(err));
    } else {
        eprintln!("error: unknown: An error occurred");
    }
}
