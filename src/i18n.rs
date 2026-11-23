//! UI 문자열(한국어/영어). 모든 사용자 노출 문자열은 여기서만 정한다.

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Lang {
    Ko,
    En,
}

impl Lang {
    /// `pref`는 저장된 설정("system" | "ko" | "en"), `system`은 첫 선호 언어(예: "ko-KR").
    pub fn resolve(pref: &str, system: Option<&str>) -> Lang {
        match pref {
            "ko" => Lang::Ko,
            "en" => Lang::En,
            _ if system.is_some_and(|s| s.starts_with("ko")) => Lang::Ko,
            _ => Lang::En,
        }
    }
}

/// 고정 문자열 키.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum T {
    // 메뉴
    Settings,
    LaunchAtLogin,
    Quit,
    Copy,
    // 알림
    LoginItemFailed,
    LoadFailed,
    SaveFailed,
    // 상태
    Connecting,
    Reconnecting,
    Connected,
    // 설정 창
    WindowTitle,
    TabTunnels,
    TabGeneral,
    Language,
    Korean,
    English,
    System,
    Add,
    Fill,
    Delete,
    Save,
    Cancel,
    ShowInProd,
    TargetPlaceholder,
    Paste,
    Name,
    Prod,
    Context,
    Namespace,
    Target,
    LocalPort,
    RemotePort,
    UrlOptional,
    // 편집 메뉴
    Undo,
    Cut,
    SelectAll,
    Close,
}

impl T {
    #[cfg(test)]
    pub const ALL: [T; 37] = [
        T::Settings, T::LaunchAtLogin, T::Quit, T::Copy, T::LoginItemFailed, T::LoadFailed, T::SaveFailed,
        T::Connecting, T::Reconnecting, T::Connected, T::WindowTitle, T::TabTunnels, T::TabGeneral, T::Language, T::Korean, T::English, T::System, T::Add, T::Fill, T::Delete,
        T::Save, T::Cancel, T::ShowInProd, T::TargetPlaceholder, T::Paste, T::Name, T::Prod, T::Context,
        T::Namespace, T::Target, T::LocalPort, T::RemotePort, T::UrlOptional, T::Undo, T::Cut, T::SelectAll,
        T::Close,
    ];

    /// (한국어, 영어)
    fn pair(self) -> (&'static str, &'static str) {
        match self {
            T::Settings => ("설정…", "Settings…"),
            T::LaunchAtLogin => ("로그인 시 실행", "Launch at Login"),
            T::Quit => ("종료", "Quit"),
            T::Copy => ("복사", "Copy"),
            T::LoginItemFailed => ("로그인 항목 변경 실패", "Couldn't change login item"),
            T::LoadFailed => ("터널 목록을 읽지 못했습니다", "Couldn't read the tunnel list"),
            T::SaveFailed => ("저장 실패", "Save failed"),
            T::Connecting => ("연결 중…", "Connecting…"),
            T::Reconnecting => ("재연결 중…", "Reconnecting…"),
            T::Connected => ("연결됨", "Connected"),
            T::WindowTitle => ("설정", "Settings"),
            T::TabTunnels => ("터널", "Tunnels"),
            T::TabGeneral => ("일반", "General"),
            T::Language => ("언어", "Language"),
            T::Korean => ("한국어", "Korean"),
            T::English => ("영어", "English"),
            T::System => ("시스템", "System"),
            T::Add => ("추가", "Add"),
            T::Fill => ("채우기", "Fill"),
            T::Delete => ("삭제", "Delete"),
            T::Save => ("저장", "Save"),
            T::Cancel => ("취소", "Cancel"),
            T::ShowInProd => ("prod 구역에 표시", "Show in prod section"),
            T::TargetPlaceholder => ("svc/이름 또는 pod/이름", "svc/name or pod/name"),
            T::Paste => ("붙여넣기", "Paste"),
            T::Name => ("이름", "Name"),
            T::Prod => ("운영", "Production"),
            T::Context => ("Context", "Context"),
            T::Namespace => ("Namespace", "Namespace"),
            T::Target => ("대상", "Target"),
            T::LocalPort => ("로컬 포트", "Local port"),
            T::RemotePort => ("원격 포트", "Remote port"),
            T::UrlOptional => ("URL(선택)", "URL (optional)"),
            T::Undo => ("실행 취소", "Undo"),
            T::Cut => ("오려두기", "Cut"),
            T::SelectAll => ("모두 선택", "Select All"),
            T::Close => ("닫기", "Close"),
        }
    }
}

pub fn t(lang: Lang, k: T) -> &'static str {
    let (ko, en) = k.pair();
    if lang == Lang::Ko { ko } else { en }
}

/// 값이 들어가는 메시지(에러·경고·상태).
#[derive(Clone, Debug, PartialEq)]
pub enum Msg {
    /// kubectl stderr 마지막 줄 등 번역하지 않는 원문.
    Raw(String),
    SpawnFailed(String),
    Exited(String),
    PortBusy(u64),
    Failed(String, u64),
    NotPortForward,
    NoTarget,
    NoPorts,
    NoLocalPort,
    Required(T),
    PortRange(T),
    PortInUse(u16, String),
    SeedSaveFailed(String),
    /// 경로, 에러, 옮긴 경로 또는 옮기기 실패 이유
    ReadFailed(String, String, Result<String, String>),
    BadFormat(String, String),
}

pub fn msg(lang: Lang, m: &Msg) -> String {
    let ko = lang == Lang::Ko;
    let f = |k: T| t(lang, k);
    match m {
        Msg::Raw(s) => s.clone(),
        Msg::SpawnFailed(e) => if ko { format!("kubectl 실행 실패: {e}") } else { format!("Couldn't run kubectl: {e}") },
        Msg::Exited(c) => if ko { format!("kubectl 종료 ({c})") } else { format!("kubectl exited ({c})") },
        Msg::PortBusy(s) => if ko { format!("포트 사용 중 · {s}초 후 재시도") } else { format!("Port in use · retry in {s}s") },
        Msg::Failed(e, s) => if ko { format!("실패: {e} · {s}초 후 재시도") } else { format!("Failed: {e} · retry in {s}s") },
        Msg::NotPortForward => if ko { "port-forward 명령이 아닙니다" } else { "Not a port-forward command" }.into(),
        Msg::NoTarget => if ko { "대상이 없습니다" } else { "Missing target" }.into(),
        Msg::NoPorts => if ko { "포트가 없습니다" } else { "Missing ports" }.into(),
        Msg::NoLocalPort => if ko { "로컬 포트가 없습니다 (:원격 형식은 지원하지 않음)" } else { "Missing local port (:remote form isn't supported)" }.into(),
        Msg::Required(k) => if ko { format!("{}을(를) 입력하세요", f(*k)) } else { format!("Enter {}", f(*k)) },
        Msg::PortRange(k) => if ko { format!("{}는 1~65535 사이 숫자여야 합니다", f(*k)) } else { format!("{} must be a number from 1 to 65535", f(*k)) },
        Msg::PortInUse(p, n) => if ko { format!("로컬 포트 {p}는 '{n}'에서 이미 사용 중입니다") } else { format!("Local port {p} is already used by '{n}'") },
        Msg::SeedSaveFailed(e) => if ko { format!("기본 목록 저장 실패: {e}") } else { format!("Couldn't save the default list: {e}") },
        Msg::ReadFailed(p, e, moved) => match (ko, moved) {
            (true, Ok(bad)) => format!("{p} 읽기 실패({e}). {bad}로 옮겼습니다."),
            (true, Err(e2)) => format!("{p} 읽기 실패({e}). 옮기기도 실패({e2})."),
            (false, Ok(bad)) => format!("Couldn't read {p} ({e}). Moved it to {bad}."),
            (false, Err(e2)) => format!("Couldn't read {p} ({e}). Moving it also failed ({e2})."),
        },
        Msg::BadFormat(e, bad) => if ko { format!("tunnels.json 형식 오류({e}). {bad}로 옮겼습니다.") } else { format!("tunnels.json is malformed ({e}). Moved it to {bad}.") },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_key_has_both_languages() {
        for k in T::ALL {
            let (ko, en) = k.pair();
            assert!(!ko.is_empty() && !en.is_empty(), "{k:?}");
            // 영어 문자열에 한글이 섞이면 번역 누락.
            assert!(!en.chars().any(|c| ('가'..='힣').contains(&c)), "{k:?}: {en}");
        }
    }

    #[test]
    fn resolve_language() {
        assert_eq!(Lang::resolve("ko", Some("en-US")), Lang::Ko);
        assert_eq!(Lang::resolve("en", Some("ko-KR")), Lang::En);
        assert_eq!(Lang::resolve("system", Some("ko-KR")), Lang::Ko);
        assert_eq!(Lang::resolve("system", Some("ja-JP")), Lang::En);
        assert_eq!(Lang::resolve("", None), Lang::En);
    }
}
