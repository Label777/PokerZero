//! Разбор параметров программы solve.

use std::process::{Command, Output};

fn solve(extra: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_solve"))
        .args(["--game", "kuhn", "--algo", "mccfr-p", "--iters", "10"])
        .args(extra)
        .output()
        .unwrap()
}

/// При шкале avg сожаление не опускается ниже -1: такой порог молча отключил бы
/// отсечение.
#[test]
fn unreachable_average_threshold_is_an_error() {
    for x in ["-1", "-11.538", "-inf"] {
        let out = solve(&["--prune-threshold", x]);
        assert_eq!(out.status.code(), Some(2), "{x}");
        assert!(out.stdout.is_empty());
    }
    assert!(solve(&["--prune-threshold", "-0.99"]).status.success());
    // Порядок параметров не важен, у постоянного порога такого предела нет.
    for args in [
        ["--prune-scale", "const", "--prune-threshold", "-11.538"],
        ["--prune-threshold", "-11.538", "--prune-scale", "const"],
    ] {
        assert!(solve(&args).status.success());
    }
}
