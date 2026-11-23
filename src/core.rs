//! UI와 무관한 로직: 터널 설정·저장, 붙여넣기 파서, 폼 검증, 백오프, kubectl 프로세스 감시.

use crate::i18n::{Lang, Msg, T, msg, t};
use serde::{Deserialize, Serialize};
use std::io::{BufRead, BufReader};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Tunnel {
    pub name: String,
    pub prod: bool,
    pub context: String,
    pub namespace: String,
    pub target: String,
    pub local_port: u16,
    pub remote_port: u16,
    #[serde(default)]
    pub url: String,
}

impl Tunnel {
    pub fn kubectl_args(&self) -> Vec<String> {
        vec![
            "--context".into(),
            self.context.clone(),
            "-n".into(),
            self.namespace.clone(),
            "port-forward".into(),
            self.target.clone(),
            format!("{}:{}", self.local_port, self.remote_port),
        ]
    }

    /// 복사 버튼 내용: URL이 있으면 URL, 없으면 127.0.0.1:<로컬포트>.
    pub fn copy_text(&self) -> String {
        if self.url.is_empty() {
            format!("127.0.0.1:{}", self.local_port)
        } else {
            self.url.clone()
        }
    }
}

const DEV_CTX: &str = "arn:aws:eks:us-east-1:123456789012:cluster/example-dev";
const PROD_CTX: &str = "arn:aws:eks:us-east-1:123456789012:cluster/example-prod";

/// 첫 실행 기본값(예시). 설정 화면에서 자기 클러스터에 맞게 바꾼다.
pub fn seed() -> Vec<Tunnel> {
    let t = |name: &str, prod: bool, ns: &str, target: &str, l: u16, r: u16, url: &str| Tunnel {
        name: name.into(),
        prod,
        context: if prod { PROD_CTX } else { DEV_CTX }.into(),
        namespace: ns.into(),
        target: target.into(),
        local_port: l,
        remote_port: r,
        url: url.into(),
    };
    vec![
        t("Grafana", false, "monitoring", "svc/kube-prometheus-stack-grafana", 10000, 80, "http://dev-grafana.localhost:10000"),
        t("ArgoCD", false, "argocd", "svc/argocd-server", 10001, 443, "https://dev-argocd.localhost:10001"),
        t("Jenkins", false, "jenkins", "svc/jenkins", 10002, 8080, "http://dev-jenkins.localhost:10002"),
        t("DB", false, "default", "pod/db-proxy", 10003, 3306, ""),
        t("Grafana", true, "monitoring", "svc/kube-prometheus-stack-grafana", 11000, 80, "http://prod-grafana.localhost:11000"),
        t("ArgoCD", true, "argocd", "svc/argocd-server", 11001, 443, "https://prod-argocd.localhost:11001"),
        t("DB", true, "default", "pod/db-proxy", 11002, 3306, ""),
    ]
}

pub fn config_path() -> PathBuf {
    let home = std::env::var("HOME").unwrap_or_default();
    PathBuf::from(home).join("Library/Application Support/TunnelBar/tunnels.json")
}

/// 파일이 없으면 기본값을 저장하고 돌려준다. 읽을 수 없는 파일은 `.bad`로 옮겨 보존하고 경고를 돌려준다.
pub fn load(path: &Path) -> (Vec<Tunnel>, Option<Msg>) {
    let text = match std::fs::read_to_string(path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            let s = seed();
            let warn = save(path, &s).err().map(|e| Msg::SeedSaveFailed(e.to_string()));
            return (s, warn);
        }
        Err(e) => {
            // 빈 목록으로 저장할 때 원본을 덮어쓰지 않도록 먼저 옮긴다.
            let bad = path.with_extension("json.bad");
            let moved = std::fs::rename(path, &bad).map(|()| bad.display().to_string()).map_err(|e2| e2.to_string());
            return (Vec::new(), Some(Msg::ReadFailed(path.display().to_string(), e.to_string(), moved)));
        }
    };
    match serde_json::from_str(&text) {
        Ok(v) => (v, None),
        Err(e) => {
            let bad = path.with_extension("json.bad");
            let _ = std::fs::rename(path, &bad);
            (Vec::new(), Some(Msg::BadFormat(e.to_string(), bad.display().to_string())))
        }
    }
}

pub fn save(path: &Path, tunnels: &[Tunnel]) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, serde_json::to_string_pretty(tunnels)?)?;
    std::fs::rename(tmp, path)
}

// ---------- 붙여넣기 파서 ----------

#[derive(Debug, Default, PartialEq)]
pub struct Parsed {
    pub context: Option<String>,
    pub namespace: Option<String>,
    pub target: String,
    pub local_port: String,
    pub remote_port: String,
}

/// 따옴표·백슬래시 줄바꿈을 처리하는 간단한 셸 단어 분리.
fn shell_words(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut has = false;
    let mut quote: Option<char> = None;
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        match (quote, c) {
            (Some(q), c) if c == q => quote = None,
            (Some(_), c) => cur.push(c),
            (None, '\'' | '"') => {
                quote = Some(c);
                has = true;
            }
            (None, '\\') => match chars.next() {
                Some('\n') | None => {}
                Some(n) => {
                    cur.push(n);
                    has = true;
                }
            },
            (None, c) if c.is_whitespace() => {
                if has {
                    out.push(std::mem::take(&mut cur));
                    has = false;
                }
            }
            (None, c) => {
                cur.push(c);
                has = true;
            }
        }
    }
    if has {
        out.push(cur);
    }
    out
}

/// `kubectl ... port-forward <대상> <로컬>:<원격>` 명령줄을 폼 값으로 바꾼다.
pub fn parse_command(cmd: &str) -> Result<Parsed, Msg> {
    let words = shell_words(cmd.trim().trim_start_matches('$'));
    if !words.iter().any(|w| w == "port-forward") {
        return Err(Msg::NotPortForward);
    }
    let mut p = Parsed::default();
    let mut positional = Vec::new();
    let mut it = words.into_iter().skip_while(|w| !w.ends_with("kubectl")).skip(1).peekable();
    while let Some(w) = it.next() {
        let (flag, inline) = match w.split_once('=') {
            Some((f, v)) if f.starts_with('-') => (f.to_string(), Some(v.to_string())),
            _ => (w.clone(), None),
        };
        let mut value = || inline.clone().or_else(|| it.next());
        match flag.as_str() {
            "--context" => p.context = value(),
            "-n" | "--namespace" => p.namespace = value(),
            // 값을 받는 그 밖의 옵션은 값까지 건너뛴다.
            "--address" | "--kubeconfig" | "--cluster" | "--user" | "--pod-running-timeout" | "-s" | "--server" => {
                value();
            }
            f if f.starts_with("-n") && f.len() > 2 && !f.starts_with("--") => p.namespace = Some(f[2..].to_string()),
            f if f.starts_with('-') => {}
            "port-forward" => {}
            _ => positional.push(w),
        }
    }
    let mut pos = positional.into_iter();
    p.target = pos.next().ok_or(Msg::NoTarget)?;
    if !p.target.contains('/') {
        p.target = format!("pod/{}", p.target);
    }
    let ports = pos.next().ok_or(Msg::NoPorts)?;
    let (l, r) = ports.split_once(':').unwrap_or((&ports, &ports));
    if l.is_empty() {
        return Err(Msg::NoLocalPort);
    }
    p.local_port = l.into();
    p.remote_port = r.into();
    Ok(p)
}

// ---------- 폼 검증 ----------

#[derive(Debug, Default, Clone)]
pub struct Form {
    pub name: String,
    pub prod: bool,
    pub context: String,
    pub namespace: String,
    pub target: String,
    pub local_port: String,
    pub remote_port: String,
    pub url: String,
}

fn port(label: T, s: &str) -> Result<u16, Msg> {
    match s.trim().parse::<u32>() {
        Ok(n) if (1..=65535).contains(&n) => Ok(n as u16),
        _ => Err(Msg::PortRange(label)),
    }
}

/// `others`는 기존 목록, `editing`은 수정 중인 항목 위치(새 항목이면 None).
pub fn validate(f: &Form, others: &[Tunnel], editing: Option<usize>) -> Result<Tunnel, Msg> {
    for (label, v) in [(T::Name, &f.name), (T::Context, &f.context), (T::Namespace, &f.namespace), (T::Target, &f.target), (T::LocalPort, &f.local_port), (T::RemotePort, &f.remote_port)] {
        if v.trim().is_empty() {
            return Err(Msg::Required(label));
        }
    }
    let local_port = port(T::LocalPort, &f.local_port)?;
    let remote_port = port(T::RemotePort, &f.remote_port)?;
    if let Some((_, dup)) = others.iter().enumerate().find(|(i, t)| Some(*i) != editing && t.local_port == local_port) {
        return Err(Msg::PortInUse(local_port, dup.name.clone()));
    }
    Ok(Tunnel {
        name: f.name.trim().into(),
        prod: f.prod,
        context: f.context.trim().into(),
        namespace: f.namespace.trim().into(),
        target: f.target.trim().into(),
        local_port,
        remote_port,
        url: f.url.trim().into(),
    })
}

// ---------- 프로세스 감시 ----------

/// 재연결 대기: 1, 2, 4, 8, 16, 30, 30, ... 초
pub fn backoff(attempt: u32) -> Duration {
    Duration::from_secs(1u64.checked_shl(attempt).unwrap_or(u64::MAX).min(30))
}

#[derive(Clone, Debug, PartialEq)]
pub enum Status {
    Connecting { retry: bool },
    Connected,
    Waiting { msg: Msg, port_busy: bool, until: Instant },
}

pub fn status_text(lang: Lang, s: &Status, now: Instant) -> String {
    match s {
        Status::Connecting { retry: false } => t(lang, T::Connecting).into(),
        Status::Connecting { retry: true } => t(lang, T::Reconnecting).into(),
        Status::Connected => t(lang, T::Connected).into(),
        Status::Waiting { msg: m, port_busy, until } => {
            let secs = until.saturating_duration_since(now).as_secs_f64().ceil() as u64;
            if *port_busy {
                msg(lang, &Msg::PortBusy(secs))
            } else {
                msg(lang, &Msg::Failed(msg(lang, m), secs))
            }
        }
    }
}

struct RunState {
    stop: bool,
    pid: Option<u32>,
    status: Status,
}

pub struct Runner {
    state: Mutex<RunState>,
    cv: Condvar,
}

fn port_busy(port: u16) -> bool {
    TcpListener::bind(("127.0.0.1", port)).is_err()
}

impl Runner {
    /// kubectl을 띄우고, 꺼질 때까지 죽으면 백오프 후 다시 띄우는 스레드를 시작한다.
    pub fn start(t: Tunnel, path: String) -> Arc<Runner> {
        let r = Arc::new(Runner {
            state: Mutex::new(RunState { stop: false, pid: None, status: Status::Connecting { retry: false } }),
            cv: Condvar::new(),
        });
        let r2 = r.clone();
        std::thread::spawn(move || r2.run(&t, &path));
        r
    }

    pub fn status(&self) -> Status {
        self.state.lock().unwrap().status.clone()
    }

    #[cfg(test)]
    pub fn pid(&self) -> Option<u32> {
        self.state.lock().unwrap().pid
    }

    pub fn stop(&self) {
        let mut s = self.state.lock().unwrap();
        s.stop = true;
        if let Some(pid) = s.pid {
            unsafe { libc::kill(pid as i32, libc::SIGTERM) };
        }
        self.cv.notify_all();
    }

    fn set(&self, status: Status) -> bool {
        let mut s = self.state.lock().unwrap();
        if !s.stop {
            s.status = status;
        }
        !s.stop
    }

    fn run(self: &Arc<Self>, t: &Tunnel, path: &str) {
        let mut attempt = 0u32;
        loop {
            if !self.set(Status::Connecting { retry: attempt > 0 }) {
                return;
            }
            let (msg, port_busy) = if port_busy(t.local_port) {
                (Msg::Raw(String::new()), true)
            } else {
                let (msg, connected) = self.run_once(t, path);
                if connected {
                    attempt = 0;
                }
                (msg, false)
            };
            let wait = backoff(attempt);
            attempt += 1;
            if !self.set(Status::Waiting { msg, port_busy, until: Instant::now() + wait }) {
                return;
            }
            let s = self.state.lock().unwrap();
            let s = self.cv.wait_timeout_while(s, wait, |s| !s.stop).unwrap().0;
            if s.stop {
                return;
            }
        }
    }

    /// kubectl 한 번 실행. (마지막 에러 한 줄, 연결된 적 있는지)
    fn run_once(self: &Arc<Self>, t: &Tunnel, path: &str) -> (Msg, bool) {
        let child = Command::new("kubectl")
            .args(t.kubectl_args())
            .env("PATH", path)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn();
        let mut child = match child {
            Ok(c) => c,
            Err(e) => return (Msg::SpawnFailed(e.to_string()), false),
        };
        {
            let mut s = self.state.lock().unwrap();
            if s.stop {
                let _ = child.kill();
            }
            s.pid = Some(child.id());
        }
        let out = child.stdout.take().unwrap();
        let me = self.clone();
        let out_thread = std::thread::spawn(move || {
            let mut connected = false;
            for line in BufReader::new(out).lines().map_while(Result::ok) {
                if !connected && line.contains("Forwarding from") {
                    connected = true;
                    me.set(Status::Connected);
                }
            }
            connected
        });
        let err = child.stderr.take().unwrap();
        let err_thread = std::thread::spawn(move || {
            BufReader::new(err).lines().map_while(Result::ok).filter(|l| !l.trim().is_empty()).last()
        });
        let code = child.wait();
        self.state.lock().unwrap().pid = None;
        let connected = out_thread.join().unwrap_or(false);
        let last = err_thread.join().ok().flatten();
        let msg = match (last, code) {
            (Some(l), _) => Msg::Raw(l.trim().to_string()),
            (None, Ok(c)) => Msg::Exited(c.to_string()),
            (None, Err(e)) => Msg::Raw(e.to_string()),
        };
        (msg, connected)
    }
}

/// GUI 앱 PATH는 /usr/bin:/bin 뿐이라 로그인 셸의 PATH를 한 번 읽어 쓴다.
pub fn login_path() -> String {
    let shell = std::env::var("SHELL").unwrap_or_else(|_| "/bin/zsh".into());
    Command::new(shell)
        .args(["-lic", "echo $PATH"])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()
        .and_then(|o| String::from_utf8_lossy(&o.stdout).lines().rev().find(|l| l.contains("/bin")).map(|l| l.trim().to_string()))
        .unwrap_or_else(|| "/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin:/usr/sbin:/sbin".into())
}

/// kubeconfig의 context 이름 목록.
pub fn kube_contexts(path: &str) -> Vec<String> {
    Command::new("kubectl")
        .args(["config", "get-contexts", "-o", "name"])
        .env("PATH", path)
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).lines().map(str::to_string).filter(|l| !l.is_empty()).collect())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmpdir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("tunnelbar-test-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    // ----- 파서 -----

    #[test]
    fn parse_design_example() {
        let p = parse_command("kubectl --context arn:aws:eks:us-east-1:123456789012:cluster/example-dev -n monitoring port-forward svc/kube-prometheus-stack-grafana 10000:80").unwrap();
        assert_eq!(p.context.as_deref(), Some(DEV_CTX));
        assert_eq!(p.namespace.as_deref(), Some("monitoring"));
        assert_eq!(p.target, "svc/kube-prometheus-stack-grafana");
        assert_eq!((p.local_port.as_str(), p.remote_port.as_str()), ("10000", "80"));
    }

    #[test]
    fn parse_equals_flags_and_order() {
        let p = parse_command("kubectl port-forward --namespace=argocd svc/argocd-server 8080:443 --context=dev").unwrap();
        assert_eq!(p.context.as_deref(), Some("dev"));
        assert_eq!(p.namespace.as_deref(), Some("argocd"));
        assert_eq!(p.target, "svc/argocd-server");
        assert_eq!(p.local_port, "8080");
        assert_eq!(p.remote_port, "443");
    }

    #[test]
    fn parse_single_port_means_same() {
        let p = parse_command("kubectl -n jenkins port-forward svc/jenkins 8080").unwrap();
        assert_eq!((p.local_port.as_str(), p.remote_port.as_str()), ("8080", "8080"));
        assert_eq!(p.context, None);
    }

    #[test]
    fn parse_bare_pod_name() {
        let p = parse_command("kubectl -n default port-forward db-proxy 13306:3306").unwrap();
        assert_eq!(p.target, "pod/db-proxy");
    }

    #[test]
    fn parse_attached_short_namespace() {
        let p = parse_command("kubectl -nmonitoring port-forward svc/g 1:2").unwrap();
        assert_eq!(p.namespace.as_deref(), Some("monitoring"));
    }

    #[test]
    fn parse_skips_address_value() {
        let p = parse_command("kubectl port-forward --address 0.0.0.0 -n x svc/y 10:20").unwrap();
        assert_eq!(p.target, "svc/y");
        assert_eq!(p.namespace.as_deref(), Some("x"));
    }

    #[test]
    fn parse_quotes_dollar_prompt_and_continuation() {
        let p = parse_command("$ kubectl --context 'my ctx' \\\n  -n \"ns\" port-forward svc/a 1:2").unwrap();
        assert_eq!(p.context.as_deref(), Some("my ctx"));
        assert_eq!(p.namespace.as_deref(), Some("ns"));
        assert_eq!(p.target, "svc/a");
    }

    #[test]
    fn parse_full_kubectl_path_and_env_prefix() {
        let p = parse_command("KUBECONFIG=x /opt/homebrew/bin/kubectl -n a port-forward svc/b 3:4").unwrap();
        assert_eq!(p.namespace.as_deref(), Some("a"));
        assert_eq!(p.target, "svc/b");
    }

    #[test]
    fn parse_rejects_non_port_forward() {
        assert!(parse_command("kubectl get pods").is_err());
        assert!(parse_command("").is_err());
    }

    #[test]
    fn parse_rejects_missing_parts() {
        assert!(parse_command("kubectl port-forward").is_err());
        assert!(parse_command("kubectl port-forward svc/a").is_err());
        assert!(parse_command("kubectl port-forward svc/a :80").is_err());
    }

    #[test]
    fn shell_words_basic() {
        assert_eq!(shell_words(" a  'b c' \"d\"e "), vec!["a", "b c", "de"]);
        assert_eq!(shell_words("''"), vec![""]);
        assert!(shell_words("   ").is_empty());
    }

    // ----- 검증 -----

    fn form() -> Form {
        Form {
            name: " Grafana ".into(),
            prod: false,
            context: "ctx".into(),
            namespace: "monitoring".into(),
            target: "svc/g".into(),
            local_port: "10000".into(),
            remote_port: "80".into(),
            url: "".into(),
        }
    }

    #[test]
    fn validate_ok_trims() {
        let t = validate(&form(), &[], None).unwrap();
        assert_eq!(t.name, "Grafana");
        assert_eq!(t.local_port, 10000);
        assert_eq!(t.remote_port, 80);
    }

    #[test]
    fn validate_required_fields() {
        for f in [
            Form { name: " ".into(), ..form() },
            Form { context: "".into(), ..form() },
            Form { namespace: "".into(), ..form() },
            Form { target: "".into(), ..form() },
            Form { local_port: "".into(), ..form() },
            Form { remote_port: "".into(), ..form() },
        ] {
            assert!(matches!(validate(&f, &[], None).unwrap_err(), Msg::Required(_)));
        }
    }

    #[test]
    fn validate_url_optional() {
        assert!(validate(&Form { url: "".into(), ..form() }, &[], None).is_ok());
    }

    #[test]
    fn validate_port_range() {
        for bad in ["0", "65536", "-1", "abc", "1.5", "99999999999"] {
            assert!(validate(&Form { local_port: bad.into(), ..form() }, &[], None).is_err(), "{bad}");
            assert!(validate(&Form { remote_port: bad.into(), ..form() }, &[], None).is_err(), "{bad}");
        }
        for ok in ["1", "65535", " 8080 "] {
            assert!(validate(&Form { local_port: ok.into(), ..form() }, &[], None).is_ok(), "{ok}");
        }
    }

    #[test]
    fn validate_duplicate_local_port() {
        let existing = seed();
        let err = validate(&form(), &existing, None).unwrap_err();
        assert_eq!(err, Msg::PortInUse(10000, "Grafana".into()));
        assert_eq!(msg(Lang::Ko, &err), "로컬 포트 10000는 'Grafana'에서 이미 사용 중입니다");
        assert_eq!(msg(Lang::En, &err), "Local port 10000 is already used by 'Grafana'");
    }

    #[test]
    fn validate_duplicate_ignores_self_when_editing() {
        let existing = seed();
        assert!(validate(&form(), &existing, Some(0)).is_ok());
        assert!(validate(&form(), &existing, Some(1)).is_err());
    }

    #[test]
    fn validate_same_remote_port_allowed() {
        let existing = seed();
        assert!(validate(&Form { local_port: "12345".into(), ..form() }, &existing, None).is_ok());
    }

    // ----- 시드·복사·인자 -----

    #[test]
    fn seed_has_seven_unique_ports() {
        let s = seed();
        assert_eq!(s.len(), 7);
        let mut ports: Vec<_> = s.iter().map(|t| t.local_port).collect();
        ports.sort();
        ports.dedup();
        assert_eq!(ports.len(), 7);
        assert_eq!(s.iter().filter(|t| t.prod).count(), 3);
        for t in &s {
            if !t.url.is_empty() {
                assert!(t.url.ends_with(&format!(":{}", t.local_port)));
                assert!(t.url.contains(if t.prod { "://prod-" } else { "://dev-" }));
            }
        }
    }

    #[test]
    fn seed_entries_pass_validation() {
        let s = seed();
        for (i, t) in s.iter().enumerate() {
            let f = Form {
                name: t.name.clone(),
                prod: t.prod,
                context: t.context.clone(),
                namespace: t.namespace.clone(),
                target: t.target.clone(),
                local_port: t.local_port.to_string(),
                remote_port: t.remote_port.to_string(),
                url: t.url.clone(),
            };
            assert_eq!(&validate(&f, &s, Some(i)).unwrap(), t);
        }
    }

    #[test]
    fn copy_text_url_or_address() {
        let s = seed();
        assert_eq!(s[0].copy_text(), "http://dev-grafana.localhost:10000");
        assert_eq!(s[3].copy_text(), "127.0.0.1:10003");
    }

    #[test]
    fn kubectl_args_shape() {
        assert_eq!(
            seed()[0].kubectl_args(),
            vec!["--context", DEV_CTX, "-n", "monitoring", "port-forward", "svc/kube-prometheus-stack-grafana", "10000:80"]
        );
    }

    #[test]
    fn args_roundtrip_through_parser() {
        for t in seed() {
            let p = parse_command(&format!("kubectl {}", t.kubectl_args().join(" "))).unwrap();
            assert_eq!(p.context.as_deref(), Some(t.context.as_str()));
            assert_eq!(p.namespace.as_deref(), Some(t.namespace.as_str()));
            assert_eq!(p.target, t.target);
            assert_eq!(p.local_port, t.local_port.to_string());
            assert_eq!(p.remote_port, t.remote_port.to_string());
        }
    }

    // ----- 저장 -----

    #[test]
    fn load_missing_seeds_and_writes() {
        let p = tmpdir("seed").join("sub/tunnels.json");
        let (v, warn) = load(&p);
        assert_eq!(warn, None);
        assert_eq!(v, seed());
        assert!(p.exists());
        assert_eq!(load(&p).0, seed());
    }

    #[test]
    fn save_load_roundtrip() {
        let p = tmpdir("rt").join("tunnels.json");
        let mut v = seed();
        v.truncate(2);
        v[1].url = "".into();
        save(&p, &v).unwrap();
        assert_eq!(load(&p), (v, None));
        assert!(!p.with_extension("json.tmp").exists());
    }

    #[test]
    fn load_corrupt_moves_aside() {
        let p = tmpdir("bad").join("tunnels.json");
        std::fs::write(&p, "{not json").unwrap();
        let (v, warn) = load(&p);
        assert!(v.is_empty());
        assert!(msg(Lang::Ko, &warn.unwrap()).contains("형식 오류"));
        assert!(!p.exists());
        assert_eq!(std::fs::read_to_string(p.with_extension("json.bad")).unwrap(), "{not json");
    }

    #[test]
    fn load_unreadable_moves_aside_so_save_keeps_original() {
        let p = tmpdir("unread").join("tunnels.json");
        std::fs::write(&p, b"\xff\xfe not utf8").unwrap();
        let (v, warn) = load(&p);
        assert!(v.is_empty());
        assert!(msg(Lang::Ko, &warn.unwrap()).contains("읽기 실패"));
        save(&p, &seed()[..1]).unwrap();
        assert_eq!(std::fs::read(p.with_extension("json.bad")).unwrap(), b"\xff\xfe not utf8");
    }

    #[test]
    fn load_missing_url_field_defaults_empty() {
        let p = tmpdir("nourl").join("tunnels.json");
        std::fs::write(&p, r#"[{"name":"a","prod":false,"context":"c","namespace":"n","target":"svc/x","local_port":1,"remote_port":2}]"#).unwrap();
        assert_eq!(load(&p).0[0].url, "");
    }

    // ----- 백오프·상태 -----

    #[test]
    fn backoff_sequence() {
        let v: Vec<u64> = (0..8).map(|a| backoff(a).as_secs()).collect();
        assert_eq!(v, [1, 2, 4, 8, 16, 30, 30, 30]);
        assert_eq!(backoff(64).as_secs(), 30);
        assert_eq!(backoff(u32::MAX).as_secs(), 30);
    }

    #[test]
    fn status_texts() {
        let now = Instant::now();
        let ko = |s: &Status| status_text(Lang::Ko, s, now);
        let en = |s: &Status| status_text(Lang::En, s, now);
        assert_eq!(ko(&Status::Connected), "연결됨");
        assert_eq!(ko(&Status::Connecting { retry: false }), "연결 중…");
        assert_eq!(ko(&Status::Connecting { retry: true }), "재연결 중…");
        assert_eq!(en(&Status::Connected), "Connected");
        assert_eq!(en(&Status::Connecting { retry: false }), "Connecting…");
        assert_eq!(en(&Status::Connecting { retry: true }), "Reconnecting…");
        let w = Status::Waiting { msg: Msg::Raw("boom".into()), port_busy: false, until: now + Duration::from_secs(4) };
        assert_eq!(ko(&w), "실패: boom · 4초 후 재시도");
        assert_eq!(en(&w), "Failed: boom · retry in 4s");
        let b = Status::Waiting { msg: Msg::Raw("".into()), port_busy: true, until: now + Duration::from_millis(1500) };
        assert_eq!(ko(&b), "포트 사용 중 · 2초 후 재시도");
        assert_eq!(en(&b), "Port in use · retry in 2s");
        let x = Status::Waiting { msg: Msg::SpawnFailed("nope".into()), port_busy: false, until: now };
        assert_eq!(ko(&x), "실패: kubectl 실행 실패: nope · 0초 후 재시도");
        assert_eq!(en(&x), "Failed: Couldn't run kubectl: nope · retry in 0s");
    }

    // ----- Runner (가짜 kubectl) -----

    fn fake_kubectl(name: &str, script: &str) -> String {
        let d = tmpdir(name);
        let f = d.join("kubectl");
        std::fs::write(&f, format!("#!/bin/sh\n{script}\n")).unwrap();
        std::process::Command::new("chmod").arg("+x").arg(&f).status().unwrap();
        format!("{}:/usr/bin:/bin", d.display())
    }

    fn free_port() -> u16 {
        TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port()
    }

    fn tunnel(port: u16) -> Tunnel {
        Tunnel { local_port: port, ..seed()[0].clone() }
    }

    fn wait_for(r: &Runner, pred: impl Fn(&Status) -> bool) -> Status {
        for _ in 0..100 {
            let s = r.status();
            if pred(&s) {
                return s;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        panic!("timeout, last {:?}", r.status());
    }

    #[test]
    fn runner_connects_and_stops() {
        let path = fake_kubectl("ok", "echo \"Forwarding from 127.0.0.1:$7\"; exec sleep 60");
        let r = Runner::start(tunnel(free_port()), path);
        wait_for(&r, |s| *s == Status::Connected);
        let pid = r.pid().unwrap();
        r.stop();
        std::thread::sleep(Duration::from_millis(300));
        assert_ne!(unsafe { libc::kill(pid as i32, 0) }, 0, "child still alive");
    }

    #[test]
    fn runner_reports_last_stderr_and_retries() {
        let path = fake_kubectl("fail", "echo first >&2; echo 'error: lost connection' >&2; exit 1");
        let r = Runner::start(tunnel(free_port()), path);
        let s = wait_for(&r, |s| matches!(s, Status::Waiting { .. }));
        match &s {
            Status::Waiting { msg, port_busy, .. } => {
                assert_eq!(*msg, Msg::Raw("error: lost connection".into()));
                assert!(!port_busy);
            }
            _ => unreachable!(),
        }
        // Connecting은 수 ms라 폴링으로 못 잡는다. 다음 Waiting(새 until)이 오면 재시도한 것.
        let Status::Waiting { until, .. } = s else { unreachable!() };
        wait_for(&r, |s| matches!(s, Status::Waiting { until: u, .. } if *u != until));
        r.stop();
    }

    #[test]
    fn runner_restarts_after_kill() {
        let path = fake_kubectl("kill", "echo Forwarding from; exec sleep 60");
        let r = Runner::start(tunnel(free_port()), path);
        wait_for(&r, |s| *s == Status::Connected);
        let pid = r.pid().unwrap();
        unsafe { libc::kill(pid as i32, libc::SIGKILL) };
        wait_for(&r, |s| matches!(s, Status::Waiting { .. }));
        wait_for(&r, |s| *s == Status::Connected);
        assert_ne!(r.pid(), Some(pid));
        r.stop();
    }

    #[test]
    fn runner_port_busy() {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        let path = fake_kubectl("busy", "echo Forwarding from; exec sleep 60");
        let r = Runner::start(tunnel(port), path);
        let s = wait_for(&r, |s| matches!(s, Status::Waiting { .. }));
        assert!(matches!(s, Status::Waiting { port_busy: true, .. }));
        assert_eq!(r.pid(), None);
        r.stop();
    }

    #[test]
    fn runner_missing_kubectl() {
        let r = Runner::start(tunnel(free_port()), "/nonexistent".into());
        let s = wait_for(&r, |s| matches!(s, Status::Waiting { .. }));
        assert!(matches!(s, Status::Waiting { msg: Msg::SpawnFailed(_), .. }), "{s:?}");
        r.stop();
    }

    #[test]
    fn runner_stop_during_wait_is_quick() {
        let path = fake_kubectl("stopwait", "exit 1");
        let r = Runner::start(tunnel(free_port()), path);
        wait_for(&r, |s| matches!(s, Status::Waiting { .. }));
        let t = Instant::now();
        r.stop();
        std::thread::sleep(Duration::from_millis(100));
        assert!(t.elapsed() < Duration::from_secs(1));
        // 멈춘 뒤에는 상태가 바뀌지 않는다.
        let before = r.status();
        std::thread::sleep(Duration::from_millis(1500));
        assert_eq!(r.status(), before);
    }

    #[test]
    fn login_path_has_bin() {
        assert!(login_path().contains("/bin"));
    }
}
