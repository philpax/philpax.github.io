//! What `paxsite serve` prints, with the real binary. The rest of the server is tested from within,
//! in `src/serve/tests/`.
#![allow(clippy::disallowed_methods, clippy::disallowed_types)]

use std::{
    io::{BufRead as _, BufReader, Read},
    process::{Child, Command, Stdio},
    sync::mpsc::{Receiver, channel},
    time::Duration,
};

use paxsite_testing::{TestDir, copy_fixture};

/// Whoever asks for something that can't be made is told, but the terminal has been already.
#[test]
fn errors_are_printed_once() {
    let directory = TestDir::new("serve-cli");
    let root = directory.path();
    copy_fixture(root);
    let sheet = "assets/styles/site/page.css";
    std::fs::write(root.join(sheet), "@media {").unwrap();
    // It still says how large it is.
    let image = root.join("content/blog/first-post/wide.png");
    let good = std::fs::read(&image).unwrap();
    std::fs::write(&image, &good[..good.len() - 20]).unwrap();

    let mut command = Command::new(env!("CARGO_BIN_EXE_paxsite"));
    let command = command.args(["serve", "--port", "0"]).current_dir(root);
    let command = command.stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut server = Server(command.spawn().unwrap());
    let said = lines(server.0.stdout.take().unwrap());
    let printed = lines(server.0.stderr.take().unwrap());
    let address = wait_for(&said, "Serving at ").pop().unwrap();
    let address = address.trim_start_matches("Serving at ").to_string();
    let fails = |path: &str| {
        let response = reqwest::blocking::get(format!("{address}{path}")).unwrap();
        assert_eq!(response.status(), 500, "{path}");
        response.text().unwrap()
    };

    // There has never been a good one.
    let error = fails("/styles.css");
    assert!(error.starts_with(&format!("error: {sheet}: ")), "{error}");
    wait_for(&printed, sheet);
    let preview = "blog/first-post/wide_small.png";
    fails(&format!("/{preview}"));
    let first = wait_for(&printed, preview).pop().unwrap();
    assert!(first.starts_with("error: failed to make "), "{first}");
    let rest = || -> Vec<_> {
        let next = || printed.recv_timeout(Duration::from_secs(1)).ok();
        std::iter::from_fn(next).collect()
    };
    // What was known before is printed with it.
    let known = rest();
    assert!(known.contains(&error), "{known:#?}");
    for _ in 0..3 {
        fails("/styles.css");
        fails(&format!("/{preview}"));
    }
    assert_eq!(rest(), [""; 0]);
}

/// Stopped when dropped, also by a test that fails.
struct Server(Child);

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn lines(output: impl Read + Send + 'static) -> Receiver<String> {
    let (sender, receiver) = channel();
    std::thread::spawn(move || {
        for line in BufReader::new(output).lines().map_while(Result::ok) {
            let _ = sender.send(line);
        }
    });
    receiver
}

/// Every line up to the first that has `text` in it.
fn wait_for(lines: &Receiver<String>, text: &str) -> Vec<String> {
    let mut all = Vec::new();
    while !all.last().is_some_and(|line: &String| line.contains(text)) {
        let line = lines.recv_timeout(Duration::from_secs(60));
        all.push(line.unwrap_or_else(|_| panic!("no {text:?} after {all:#?}")));
    }
    all
}
