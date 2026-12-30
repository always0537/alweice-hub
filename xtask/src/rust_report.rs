use std::path::Path;

use crate::e2e_report::{Env, e2e_time, write_summary};
use crate::junit::{self, Outcome, TestCase};
use crate::slowest::{self, Test};

pub const WORKSPACE: &str = "rust tests";
pub const REAL_OS: &str = "rust tests (real OS)";

const LINUX_WORKSPACE_MS: u64 = 16 * 60_000;
const WINDOWS_WORKSPACE_MS: u64 = 19 * 60_000;
const LINUX_REAL_OS_MS: u64 = 5 * 60_000;
const WINDOWS_REAL_OS_MS: u64 = 2 * 60_000;

pub struct Run<'a> {
    pub step: &'a str,
    pub cases: &'a [TestCase],
    pub ms: u64,
    pub complete: bool,
    pub all: bool,
}

impl Run<'_> {
    fn total(&self) -> u64 {
        let counts = junit::counts(self.cases);
        let ran = counts.passed + counts.failed;
        if self.step == REAL_OS {
            ran
        } else {
            ran + counts.skipped
        }
    }

    fn finished(&self) -> Vec<Test> {
        self.cases
            .iter()
            .filter(|case| case.outcome != Outcome::Skipped)
            .map(|case| Test {
                name: case.name.clone(),
                location: case.binary.clone(),
                ms: case.ms,
            })
            .collect()
    }

    fn budget(&self, env: &Env) -> Option<u64> {
        if !self.all {
            return None;
        }
        // `RUNNER_OS` and `std::env::consts::OS` differ in case only.
        match (self.step, env.os_name().to_ascii_lowercase().as_str()) {
            (WORKSPACE, "linux") => Some(LINUX_WORKSPACE_MS),
            (WORKSPACE, "windows") => Some(WINDOWS_WORKSPACE_MS),
            (REAL_OS, "linux") => Some(LINUX_REAL_OS_MS),
            (REAL_OS, "windows") => Some(WINDOWS_REAL_OS_MS),
            _ => None,
        }
    }
}

struct Output {
    stdout: Vec<String>,
    markdown: String,
    warning: Option<String>,
}

fn render(run: &Run, env: &Env) -> Output {
    let step = run.step;
    let os = env.os_name();
    let total = run.total();
    let tests = run.finished();
    let finished = tests.len();
    let slowest = slowest::slowest(&tests);
    let k = slowest.len();
    let time = e2e_time(run.ms);
    let budget = run.budget(env);

    let (first, summary) = if run.complete {
        let (in_stdout, in_summary) = match budget.map(e2e_time) {
            Some(budget) => (format!(" (budget {budget})"), format!("（預算 {budget}）")),
            None => Default::default(),
        };
        (
            format!("{step} report: {total} tests, {time}{in_stdout}, slowest {k}:"),
            format!("{total} 個測試，跑測試 {time}{in_summary}"),
        )
    } else {
        (
            format!(
                "{step} report: incomplete (some tests failed), {finished} of {total} finished, slowest {k} of them:"
            ),
            format!("有測試失敗，{total} 個裡跑完 {finished} 個，只列跑完的"),
        )
    };
    let mut stdout = vec![first];
    stdout.extend(slowest::stdout_lines(&slowest));
    let table = slowest::markdown_table(&slowest);
    let markdown = format!("\n### {step}：最慢的 {k} 個測試（{os}）\n\n{summary}\n\n{table}\n");

    let on_actions = env.github_actions.as_deref() == Some("true");
    let warning = budget
        .filter(|&budget| on_actions && run.complete && run.ms > budget)
        .map(|budget| {
            format!(
                "::warning title=rust tests over budget::{os} {step} took {time}, budget {}",
                e2e_time(budget)
            )
        });
    Output {
        stdout,
        markdown,
        warning,
    }
}

fn summary_error(step: &str, markdown: &str, summary: Option<&Path>) -> Option<String> {
    let error = write_summary(markdown, summary).err()?;
    Some(format!(
        "{step} report: cannot write the step summary: {error}"
    ))
}

fn lines(run: &Run, env: &Env, summary: Option<&Path>) -> Vec<String> {
    let output = render(run, env);
    let mut lines = output.stdout;
    lines.extend(summary_error(run.step, &output.markdown, summary));
    // GitHub reads a workflow command only on a line of its own.
    lines.extend(output.warning);
    lines
}

pub fn show(run: &Run, env: &Env, summary: Option<&Path>) {
    for line in lines(run, env, summary) {
        println!("{line}");
    }
}

fn not_run_markdown(step: &str, env: &Env) -> String {
    format!("\n{step}（{}）：這次沒有跑 Rust 測試\n\n", env.os_name())
}

pub fn not_run(step: &str, env: &Env, summary: Option<&Path>) {
    if let Some(line) = summary_error(step, &not_run_markdown(step, env), summary) {
        println!("{line}");
    }
}

#[cfg(test)]
mod tests;
