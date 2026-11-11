// Pure model for tests only. Inputs represent observations supplied by a future owner;
// tokens identify modeled sources and do not authenticate a process or channel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Token(u64);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Source { Owner, Diagnostic, Process, Stdio, Reporter }

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Stage { PlatformConstruction, RunEntered, LaunchCallback, WindowCreated, FirstFrame, Ready }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Spawn { Requested, Spawned, FailedNoChild, Unknown }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Exit { Code(i32), Signal(i32) }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Event {
    Spawned, SpawnFailedNoChild, SpawnUnknown,
    Stage(Stage), DiagnosticEof, DiagnosticError,
    Exit(Exit), StdioClosed, StdioError,
    ReportDelivered, ReportFailed, Timeout,
}

#[derive(Debug)]
struct Startup {
    next_token: u64,
    sources: [Option<Token>; 5],
    spawn: Spawn,
    stage: Option<Stage>,
    exit: Option<Exit>,
    stdio_closed: bool,
    stdio_error: bool,
    diagnostic_eof: bool,
    diagnostic_error: bool,
    report: Option<bool>,
    timed_out: bool,
}

impl Source {
    fn index(self) -> usize {
        match self { Self::Owner => 0, Self::Diagnostic => 1, Self::Process => 2, Self::Stdio => 3, Self::Reporter => 4 }
    }
}

impl Startup {
    fn new() -> Self {
        Self { next_token: 0, sources: [None; 5], spawn: Spawn::Requested, stage: None,
            exit: None, stdio_closed: false, stdio_error: false, diagnostic_eof: false,
            diagnostic_error: false, report: None, timed_out: false }
    }

    // The owner retains this counter across attempts; rebinding a source retires its old token.
    fn bind(&mut self, source: Source) -> Option<Token> {
        self.next_token = self.next_token.checked_add(1)?;
        let token = Token(self.next_token);
        self.sources[source.index()] = Some(token);
        Some(token)
    }

    fn next_attempt(&mut self) -> bool {
        if !self.terminal() { return false; }
        let counter = self.next_token;
        *self = Self::new();
        self.next_token = counter;
        true
    }

    fn terminal(&self) -> bool {
        match self.spawn {
            Spawn::FailedNoChild => true,
            Spawn::Spawned => self.exit.is_some() && self.stdio_closed,
            Spawn::Requested | Spawn::Unknown => false,
        }
    }

    fn observe(&mut self, source: Source, token: Token, event: Event) -> bool {
        if self.sources[source.index()] != Some(token) { return false; }
        match (source, event) {
            (Source::Owner, Event::Spawned) if self.spawn == Spawn::Requested => self.spawn = Spawn::Spawned,
            (Source::Owner, Event::SpawnFailedNoChild) if self.spawn == Spawn::Requested => self.spawn = Spawn::FailedNoChild,
            (Source::Owner, Event::SpawnUnknown) if self.spawn == Spawn::Requested => self.spawn = Spawn::Unknown,
            (Source::Owner, Event::Timeout) => self.timed_out = true,
            (Source::Diagnostic, Event::Stage(stage))
                if self.spawn == Spawn::Spawned && !self.diagnostic_eof && !self.diagnostic_error
                    && self.stage.is_none_or(|previous| stage > previous) => self.stage = Some(stage),
            (Source::Diagnostic, Event::DiagnosticEof) if self.spawn == Spawn::Spawned && !self.diagnostic_eof && !self.diagnostic_error => self.diagnostic_eof = true,
            (Source::Diagnostic, Event::DiagnosticError) if self.spawn == Spawn::Spawned && !self.diagnostic_eof && !self.diagnostic_error => self.diagnostic_error = true,
            (Source::Process, Event::Exit(exit)) if self.spawn == Spawn::Spawned && self.exit.is_none() => self.exit = Some(exit),
            (Source::Stdio, Event::StdioClosed) if self.spawn == Spawn::Spawned && !self.stdio_closed => self.stdio_closed = true,
            (Source::Stdio, Event::StdioError) if self.spawn == Spawn::Spawned && !self.stdio_closed => self.stdio_error = true,
            (Source::Reporter, Event::ReportDelivered) if self.report.is_none() => self.report = Some(true),
            (Source::Reporter, Event::ReportFailed) if self.report.is_none() => self.report = Some(false),
            _ => return false,
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn setup() -> (Startup, Token, Token, Token, Token, Token) {
        let mut s = Startup::new();
        let o = s.bind(Source::Owner).unwrap();
        let d = s.bind(Source::Diagnostic).unwrap();
        let p = s.bind(Source::Process).unwrap();
        let io = s.bind(Source::Stdio).unwrap();
        let r = s.bind(Source::Reporter).unwrap();
        (s, o, d, p, io, r)
    }

    #[test]
    fn only_observed_stages_and_separate_failures() {
        let (mut s, o, d, p, io, r) = setup();
        assert_eq!(s.stage, None);
        assert!(!s.observe(Source::Diagnostic, d, Event::Stage(Stage::RunEntered)));
        assert!(s.observe(Source::Owner, o, Event::Spawned));
        assert!(s.observe(Source::Diagnostic, d, Event::Stage(Stage::RunEntered)));
        assert_eq!(s.stage, Some(Stage::RunEntered));
        assert!(!s.observe(Source::Diagnostic, d, Event::Stage(Stage::PlatformConstruction)));
        assert!(s.observe(Source::Diagnostic, d, Event::DiagnosticError));
        assert!(s.observe(Source::Reporter, r, Event::ReportFailed));
        assert!(s.observe(Source::Owner, o, Event::Timeout));
        assert!(s.observe(Source::Stdio, io, Event::StdioError));
        assert!(!s.terminal());
        assert_eq!(s.exit, None);
        assert!(!s.stdio_closed);
        assert!(s.observe(Source::Process, p, Event::Exit(Exit::Signal(9))));
        assert!(!s.terminal());
        assert!(s.observe(Source::Stdio, io, Event::StdioClosed));
        assert!(s.terminal());
        assert!(s.diagnostic_error && s.stdio_error && s.timed_out);
        assert_eq!(s.report, Some(false));
    }

    #[test]
    fn independent_exit_and_stdio_in_either_order() {
        for exit_first in [true, false] {
            let (mut s, o, d, p, io, _) = setup();
            assert!(s.observe(Source::Owner, o, Event::Spawned));
            assert!(s.observe(Source::Diagnostic, d, Event::DiagnosticEof));
            assert!(!s.terminal());
            if exit_first {
                assert!(s.observe(Source::Process, p, Event::Exit(Exit::Code(1))));
                assert!(!s.terminal());
                assert!(s.observe(Source::Stdio, io, Event::StdioClosed));
            } else {
                assert!(s.observe(Source::Stdio, io, Event::StdioClosed));
                assert!(!s.terminal());
                assert!(s.observe(Source::Process, p, Event::Exit(Exit::Code(0))));
            }
            assert!(s.terminal());
            assert_eq!(s.stage, None);
        }
    }

    #[test]
    fn old_sources_and_attempts_cannot_overwrite() {
        let (mut s, o, d, p, io, _) = setup();
        let d2 = s.bind(Source::Diagnostic).unwrap();
        assert!(d2.0 > d.0);
        assert!(s.observe(Source::Owner, o, Event::Spawned));
        assert!(!s.observe(Source::Diagnostic, d, Event::Stage(Stage::Ready)));
        assert!(s.observe(Source::Diagnostic, d2, Event::Stage(Stage::LaunchCallback)));
        assert!(s.observe(Source::Process, p, Event::Exit(Exit::Code(0))));
        assert!(s.observe(Source::Stdio, io, Event::StdioClosed));
        assert!(s.next_attempt());
        let owner2 = s.bind(Source::Owner).unwrap();
        let diag3 = s.bind(Source::Diagnostic).unwrap();
        assert!(diag3.0 > d2.0 && owner2.0 > io.0);
        assert!(!s.observe(Source::Owner, o, Event::Spawned));
        assert!(!s.observe(Source::Process, p, Event::Exit(Exit::Code(0))));
        assert!(s.observe(Source::Owner, owner2, Event::Spawned));
        assert!(!s.observe(Source::Diagnostic, d2, Event::Stage(Stage::Ready)));
        assert_eq!(s.stage, None);
        assert_eq!(s.exit, None);
    }

    #[test]
    fn spawn_failure_requires_positive_no_child_and_unknown_holds() {
        let (mut s, o, _, _, _, _) = setup();
        assert!(s.observe(Source::Owner, o, Event::SpawnUnknown));
        assert!(!s.observe(Source::Owner, o, Event::SpawnFailedNoChild));
        assert!(!s.next_attempt());
        let (mut s, o, _, _, _, _) = setup();
        assert!(s.observe(Source::Owner, o, Event::SpawnFailedNoChild));
        assert!(s.terminal());
        assert_eq!(s.stage, None);
        assert!(s.next_attempt());
    }

    #[test]
    fn token_overflow_does_not_reuse_identity() {
        let mut s = Startup::new();
        s.next_token = u64::MAX;
        assert_eq!(s.bind(Source::Owner), None);
        assert_eq!(s.sources[Source::Owner.index()], None);
    }

    #[test]
    fn each_stage_is_explicit_and_channel_delivery_is_separate() {
        let (mut s, o, d, _, _, r) = setup();
        assert!(s.observe(Source::Owner, o, Event::Spawned));
        for stage in [Stage::PlatformConstruction, Stage::RunEntered, Stage::LaunchCallback, Stage::WindowCreated, Stage::FirstFrame, Stage::Ready] {
            assert!(s.observe(Source::Diagnostic, d, Event::Stage(stage)));
            assert_eq!(s.stage, Some(stage));
        }
        assert!(s.observe(Source::Reporter, r, Event::ReportDelivered));
        assert_eq!(s.report, Some(true));
        assert!(!s.terminal());
    }
}
