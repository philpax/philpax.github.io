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

/// The browser gets the error with every request, but it is printed only once.
#[test]
fn errors_are_printed_once() {
    let directory = TestDir::new("serve-cli");
    let root = directory.path();
    copy_fixture(root);
    let sheet = "assets/styles/page.css";
    std::fs::write(root.join(sheet), "@media {").unwrap();
    // The size in its header is still there, so the page still wants previews of it.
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

    // Since the server started, there has been no good one to serve instead.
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
    // A new error is printed together with the known ones.
    let known = rest();
    assert!(known.contains(&error), "{known:#?}");
    for _ in 0..3 {
        fails("/styles.css");
        fails(&format!("/{preview}"));
    }
    assert_eq!(rest(), [""; 0]);
}

/// Stops the server when dropped, so also when a test fails.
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

/// Every line up to and including the first with `text` in it.
fn wait_for(lines: &Receiver<String>, text: &str) -> Vec<String> {
    let mut all = Vec::new();
    while !all.last().is_some_and(|line: &String| line.contains(text)) {
        let line = lines.recv_timeout(Duration::from_secs(60));
        all.push(line.unwrap_or_else(|_| panic!("no {text:?} after {all:#?}")));
    }
    all
}
