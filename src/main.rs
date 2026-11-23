//! TunnelBar: 메뉴 막대에서 kubectl port-forward 터널을 켜고 끄는 앱.

mod core;
mod i18n;

use crate::core::{Form, Runner, Status, Tunnel};
use crate::i18n::{Lang, T, msg, t};
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, ProtocolObject, Sel};
use objc2::{define_class, msg_send, sel, AnyThread, DefinedClass, MainThreadOnly};
use objc2_app_kit::*;
use objc2_foundation::*;
use objc2_service_management::{SMAppService, SMAppServiceStatus};
use std::cell::{Cell, OnceCell, RefCell};
use std::sync::Arc;
use std::time::Instant;

const ROW_W: f64 = 380.0;
const ROW_H: f64 = 24.0;
const FIELD_W: f64 = 320.0;

struct Entry {
    t: Tunnel,
    run: Option<Arc<Runner>>,
}

struct Row {
    dot: Retained<NSTextField>,
    status: Retained<NSTextField>,
}

struct Win {
    window: Retained<NSWindow>,
    table: Retained<NSTableView>,
    paste: Retained<NSTextField>,
    name: Retained<NSTextField>,
    prod: Retained<NSButton>,
    context: Retained<NSPopUpButton>,
    namespace: Retained<NSTextField>,
    target: Retained<NSTextField>,
    local: Retained<NSTextField>,
    remote: Retained<NSTextField>,
    url: Retained<NSTextField>,
    error: Retained<NSTextField>,
    delete: Retained<NSButton>,
    language: Retained<NSPopUpButton>,
    // 왼쪽 탭 버튼과 그 페이지 (같은 순서)
    tabs: Vec<Retained<NSButton>>,
    pages: Vec<Retained<NSView>>,
    // 언어를 바꿀 때 다시 붙이는 라벨·버튼
    labels: Vec<(Retained<NSTextField>, T)>,
    buttons: Vec<(Retained<NSButton>, T)>,
}

struct Ivars {
    path: String,
    entries: RefCell<Vec<Entry>>,
    item: OnceCell<Retained<NSStatusItem>>,
    rows: RefCell<Vec<(usize, Row)>>,
    icon: Cell<&'static [u8]>,
    win: OnceCell<Win>,
    selected: Cell<Option<usize>>,
    lang: Cell<Lang>,
}

const LANG_KEY: &str = "language";
const LANG_PREFS: [&str; 3] = ["system", "ko", "en"];

/// NSUserDefaults의 "language" 값("system" | "ko" | "en", 없으면 "system").
fn lang_pref() -> String {
    let v = NSUserDefaults::standardUserDefaults().stringForKey(&ns(LANG_KEY));
    v.map(|v| v.to_string()).filter(|v| LANG_PREFS.contains(&v.as_str())).unwrap_or_else(|| "system".into())
}

fn current_lang() -> Lang {
    let first = NSLocale::preferredLanguages().firstObject().map(|s| s.to_string());
    Lang::resolve(&lang_pref(), first.as_deref())
}

fn ns(s: &str) -> Retained<NSString> {
    NSString::from_str(s)
}

fn label(s: &str, mtm: MainThreadMarker) -> Retained<NSTextField> {
    NSTextField::labelWithString(&ns(s), mtm)
}

fn field(width: f64, mtm: MainThreadMarker) -> Retained<NSTextField> {
    let f = NSTextField::textFieldWithString(&ns(""), mtm);
    f.widthAnchor().constraintEqualToConstant(width).setActive(true);
    f
}

fn symbol(name: &str) -> Retained<NSImage> {
    let img = NSImage::imageWithSystemSymbolName_accessibilityDescription(&ns(name), Some(&ns("TunnelBar"))).expect("SF Symbol");
    img.setTemplate(true);
    img
}

/// 메뉴 막대용 SVG(18×18, 단색)를 template 이미지로 만든다.
fn svg_icon(svg: &[u8]) -> Retained<NSImage> {
    let img = NSImage::initWithData(NSImage::alloc(), &NSData::with_bytes(svg)).expect("menubar SVG");
    img.setSize(NSSize::new(18.0, 18.0));
    img.setTemplate(true);
    img
}

fn hstack(views: &[&NSView], mtm: MainThreadMarker) -> Retained<NSStackView> {
    let arr = NSArray::from_slice(views);
    let s = NSStackView::stackViewWithViews(&arr, mtm);
    s.setDistribution(NSStackViewDistribution::Fill);
    s
}

fn alert(msg: &str, info: &str, mtm: MainThreadMarker) {
    let a = NSAlert::new(mtm);
    a.setMessageText(&ns(msg));
    a.setInformativeText(&ns(info));
    NSApplication::sharedApplication(mtm).activate();
    a.runModal();
}

// 메뉴 한 줄. 클릭하면 자기 메뉴 항목의 action(토글)을 보내고 메뉴를 닫는다.
define_class!(
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    #[name = "TBRowView"]
    struct RowView;

    impl RowView {
        #[unsafe(method(drawRect:))]
        fn draw_rect(&self, _r: NSRect) {
            if self.enclosingMenuItem().is_some_and(|i| i.isHighlighted()) {
                let b = self.bounds();
                let r = NSRect::new(NSPoint::new(5.0, 0.0), NSSize::new(b.size.width - 10.0, b.size.height));
                NSColor::labelColor().colorWithAlphaComponent(0.1).setFill();
                NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(r, 4.0, 4.0).fill();
            }
        }

        #[unsafe(method(mouseUp:))]
        fn mouse_up(&self, _e: &NSEvent) {
            let Some(item) = self.enclosingMenuItem() else { return };
            if let Some(menu) = unsafe { item.menu() } {
                menu.cancelTracking();
            }
            if let Some(action) = item.action() {
                let target = item.target();
                unsafe { NSApplication::sharedApplication(self.mtm()).sendAction_to_from(action, target.as_deref(), Some(&item)) };
            }
        }
    }
);

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "TBDelegate"]
    #[ivars = Ivars]
    struct Delegate;

    unsafe impl NSObjectProtocol for Delegate {}

    unsafe impl NSApplicationDelegate for Delegate {
        #[unsafe(method(applicationWillTerminate:))]
        fn will_terminate(&self, _n: &NSNotification) {
            self.stop_all();
        }
    }

    unsafe impl NSTableViewDataSource for Delegate {
        #[unsafe(method(numberOfRowsInTableView:))]
        fn number_of_rows(&self, _t: &NSTableView) -> NSInteger {
            self.ivars().entries.borrow().len() as NSInteger
        }
    }

    unsafe impl NSControlTextEditingDelegate for Delegate {}

    unsafe impl NSTableViewDelegate for Delegate {
        #[unsafe(method_id(tableView:viewForTableColumn:row:))]
        fn view_for(&self, _t: &NSTableView, _c: Option<&NSTableColumn>, row: NSInteger) -> Option<Retained<NSView>> {
            let entries = self.ivars().entries.borrow();
            entries.get(row as usize).map(|e| {
                let t = &e.t;
                let l = label(&format!("{} {}  :{}", if t.prod { "prod" } else { "dev" }, t.name, t.local_port), self.mtm());
                Retained::into_super(Retained::into_super(l))
            })
        }

        #[unsafe(method(tableViewSelectionDidChange:))]
        fn selection_changed(&self, _n: &NSNotification) {
            let Some(w) = self.ivars().win.get() else { return };
            let row = w.table.selectedRow();
            let sel = (row >= 0).then_some(row as usize);
            self.ivars().selected.set(sel);
            let t = sel.and_then(|i| self.ivars().entries.borrow().get(i).map(|e| e.t.clone()));
            self.load_form(t.as_ref());
        }
    }

    impl Delegate {
        #[unsafe(method(toggle:))]
        fn toggle_action(&self, sender: &NSMenuItem) {
            self.toggle(sender.tag() as usize);
        }

        #[unsafe(method(copyAddress:))]
        fn copy_action(&self, sender: &NSButton) {
            if let Some(e) = self.ivars().entries.borrow().get(sender.tag() as usize) {
                let pb = NSPasteboard::generalPasteboard();
                pb.clearContents();
                pb.setString_forType(&ns(&e.t.copy_text()), unsafe { NSPasteboardTypeString });
            }
            if let Some(m) = self.ivars().item.get().and_then(|i| i.menu(self.mtm())) {
                m.cancelTracking();
            }
        }

        #[unsafe(method(tick:))]
        fn tick(&self, _t: &NSTimer) {
            self.refresh();
        }

        #[unsafe(method(manage:))]
        fn manage(&self, _s: &AnyObject) {
            self.open_settings();
        }

        #[unsafe(method(toggleLogin:))]
        fn toggle_login(&self, sender: &NSMenuItem) {
            let svc = unsafe { SMAppService::mainAppService() };
            let enabled = unsafe { svc.status() } == SMAppServiceStatus::Enabled;
            let res = unsafe { if enabled { svc.unregisterAndReturnError() } else { svc.registerAndReturnError() } };
            if let Err(e) = res {
                alert(self.t(T::LoginItemFailed), &e.localizedDescription().to_string(), self.mtm());
            }
            sender.setState(login_state());
        }

        #[unsafe(method(quit:))]
        fn quit(&self, _s: &AnyObject) {
            NSApplication::sharedApplication(self.mtm()).terminate(None);
        }

        #[unsafe(method(add:))]
        fn add(&self, _s: &AnyObject) {
            let w = self.ivars().win.get().unwrap();
            unsafe { w.table.deselectAll(None) };
            self.ivars().selected.set(None);
            self.load_form(None);
            w.window.makeFirstResponder(Some(&w.paste));
        }

        #[unsafe(method(fill:))]
        fn fill(&self, _s: &AnyObject) {
            let w = self.ivars().win.get().unwrap();
            match core::parse_command(&w.paste.stringValue().to_string()) {
                Ok(p) => {
                    if let Some(c) = p.context {
                        select_context(&w.context, &c);
                    }
                    if let Some(n) = p.namespace {
                        w.namespace.setStringValue(&ns(&n));
                    }
                    if w.name.stringValue().to_string().trim().is_empty() {
                        w.name.setStringValue(&ns(p.target.rsplit('/').next().unwrap_or(&p.target)));
                    }
                    w.target.setStringValue(&ns(&p.target));
                    w.local.setStringValue(&ns(&p.local_port));
                    w.remote.setStringValue(&ns(&p.remote_port));
                    w.error.setStringValue(&ns(""));
                }
                Err(e) => w.error.setStringValue(&ns(&msg(self.ivars().lang.get(), &e))),
            }
        }

        #[unsafe(method(save:))]
        fn save_action(&self, _s: &AnyObject) {
            let w = self.ivars().win.get().unwrap();
            let s = |f: &NSTextField| f.stringValue().to_string();
            let form = Form {
                name: s(&w.name),
                prod: w.prod.state() == NSControlStateValueOn,
                context: w.context.titleOfSelectedItem().map(|t| t.to_string()).unwrap_or_default(),
                namespace: s(&w.namespace),
                target: s(&w.target),
                local_port: s(&w.local),
                remote_port: s(&w.remote),
                url: s(&w.url),
            };
            let sel = self.ivars().selected.get();
            let res = {
                let mut entries = self.ivars().entries.borrow_mut();
                let list: Vec<Tunnel> = entries.iter().map(|e| e.t.clone()).collect();
                core::validate(&form, &list, sel).map(|t| {
                    let entry = Entry { t, run: None };
                    match sel {
                        Some(i) => {
                            // 수정한 터널은 끈다. 다시 켜면 새 설정으로 연결된다.
                            if let Some(r) = entries[i].run.take() {
                                r.stop();
                            }
                            entries[i] = entry;
                            i
                        }
                        None => {
                            entries.push(entry);
                            entries.len() - 1
                        }
                    }
                })
            };
            match res {
                Ok(i) => {
                    w.error.setStringValue(&ns(""));
                    self.persist();
                    self.rebuild_menu();
                    w.table.reloadData();
                    w.table.selectRowIndexes_byExtendingSelection(&NSIndexSet::indexSetWithIndex(i), false);
                }
                Err(e) => w.error.setStringValue(&ns(&msg(self.ivars().lang.get(), &e))),
            }
        }

        #[unsafe(method(delete:))]
        fn delete(&self, _s: &AnyObject) {
            let Some(i) = self.ivars().selected.get() else { return };
            let w = self.ivars().win.get().unwrap();
            let removed = self.ivars().entries.borrow_mut().remove(i);
            if let Some(r) = removed.run {
                r.stop();
            }
            self.persist();
            self.rebuild_menu();
            w.table.reloadData();
            unsafe { w.table.deselectAll(None) };
            self.ivars().selected.set(None);
            self.load_form(None);
        }

        #[unsafe(method(tab:))]
        fn tab(&self, sender: &NSButton) {
            self.show_tab(self.ivars().win.get().unwrap(), sender.tag() as usize);
        }

        #[unsafe(method(cancel:))]
        fn cancel(&self, _s: &AnyObject) {
            self.ivars().win.get().unwrap().window.close();
        }

        #[unsafe(method(language:))]
        fn language(&self, sender: &NSPopUpButton) {
            let pref = LANG_PREFS[sender.indexOfSelectedItem().clamp(0, 2) as usize];
            unsafe { NSUserDefaults::standardUserDefaults().setObject_forKey(Some(&ns(pref)), &ns(LANG_KEY)) };
            self.ivars().lang.set(current_lang());
            NSApplication::sharedApplication(self.mtm()).setMainMenu(Some(&edit_menu(self.ivars().lang.get(), self.mtm())));
            self.rebuild_menu();
            if let Some(w) = self.ivars().win.get() {
                self.relabel(w);
            }
        }
    }
);

fn login_state() -> NSControlStateValue {
    if unsafe { SMAppService::mainAppService().status() } == SMAppServiceStatus::Enabled { NSControlStateValueOn } else { NSControlStateValueOff }
}

fn select_context(p: &NSPopUpButton, c: &str) {
    if p.itemWithTitle(&ns(c)).is_none() {
        p.addItemWithTitle(&ns(c));
    }
    p.selectItemWithTitle(&ns(c));
}

impl Delegate {
    fn new(mtm: MainThreadMarker) -> Retained<Self> {
        let (tunnels, warn) = core::load(&core::config_path());
        let this = Self::alloc(mtm).set_ivars(Ivars {
            path: core::login_path(),
            entries: RefCell::new(tunnels.into_iter().map(|t| Entry { t, run: None }).collect()),
            item: OnceCell::new(),
            rows: RefCell::new(Vec::new()),
            icon: Cell::new(&[]),
            win: OnceCell::new(),
            selected: Cell::new(None),
            lang: Cell::new(current_lang()),
        });
        let this: Retained<Self> = unsafe { msg_send![super(this), init] };
        if let Some(w) = warn {
            alert(this.t(T::LoadFailed), &msg(this.ivars().lang.get(), &w), mtm);
        }
        this
    }

    fn t(&self, k: T) -> &'static str {
        t(self.ivars().lang.get(), k)
    }

    fn toggle(&self, i: usize) {
        {
            let mut entries = self.ivars().entries.borrow_mut();
            let Some(e) = entries.get_mut(i) else { return };
            match e.run.take() {
                Some(r) => r.stop(),
                None => e.run = Some(Runner::start(e.t.clone(), self.ivars().path.clone())),
            }
        }
        self.refresh();
    }

    fn stop_all(&self) {
        for e in self.ivars().entries.borrow_mut().iter_mut() {
            if let Some(r) = e.run.take() {
                r.stop();
            }
        }
    }

    fn persist(&self) {
        let list: Vec<Tunnel> = self.ivars().entries.borrow().iter().map(|e| e.t.clone()).collect();
        if let Err(e) = core::save(&core::config_path(), &list) {
            alert(self.t(T::SaveFailed), &e.to_string(), self.mtm());
        }
    }

    fn rebuild_menu(&self) {
        let mtm = self.mtm();
        let menu = NSMenu::new(mtm);
        menu.setAutoenablesItems(false);
        let mut rows = Vec::new();
        let entries = self.ivars().entries.borrow();
        for (prod, title) in [(false, "dev"), (true, "prod")] {
            menu.addItem(&NSMenuItem::sectionHeaderWithTitle(&ns(title), mtm));
            for (i, e) in entries.iter().enumerate().filter(|(_, e)| e.t.prod == prod) {
                let (item, row) = self.row_item(i, &e.t);
                menu.addItem(&item);
                rows.push((i, row));
            }
            menu.addItem(&NSMenuItem::separatorItem(mtm));
        }
        drop(entries);
        let add = |title: &str, action: Sel, key: &str| {
            let item = unsafe { NSMenuItem::initWithTitle_action_keyEquivalent(NSMenuItem::alloc(mtm), &ns(title), Some(action), &ns(key)) };
            unsafe { item.setTarget(Some(self)) };
            menu.addItem(&item);
            item
        };
        add(self.t(T::Settings), sel!(manage:), ",");
        add(self.t(T::LaunchAtLogin), sel!(toggleLogin:), "").setState(login_state());
        menu.addItem(&NSMenuItem::separatorItem(mtm));
        add(self.t(T::Quit), sel!(quit:), "q");
        self.ivars().item.get().unwrap().setMenu(Some(&menu));
        *self.ivars().rows.borrow_mut() = rows;
        self.ivars().icon.set(&[]);
        self.refresh();
    }

    fn row_item(&self, i: usize, t: &Tunnel) -> (Retained<NSMenuItem>, Row) {
        let mtm = self.mtm();
        let item = unsafe { NSMenuItem::initWithTitle_action_keyEquivalent(NSMenuItem::alloc(mtm), &ns(&t.name), Some(sel!(toggle:)), &ns("")) };
        unsafe { item.setTarget(Some(self)) };
        item.setTag(i as NSInteger);

        let view: Retained<RowView> = unsafe { msg_send![RowView::alloc(mtm), initWithFrame: NSRect::new(NSPoint::ZERO, NSSize::new(ROW_W, ROW_H))] };
        let dot = label("●", mtm);
        dot.setFont(Some(&NSFont::systemFontOfSize(10.0)));
        let name = label(&t.name, mtm);
        name.setFont(Some(&NSFont::menuFontOfSize(0.0)));
        let port = label(&format!(":{}", t.local_port), mtm);
        port.setFont(Some(&NSFont::monospacedDigitSystemFontOfSize_weight(13.0, unsafe { NSFontWeightRegular })));
        port.setTextColor(Some(&NSColor::secondaryLabelColor()));
        let status = label("", mtm);
        status.setFont(Some(&NSFont::systemFontOfSize(11.0)));
        status.setTextColor(Some(&NSColor::secondaryLabelColor()));
        status.setAlignment(NSTextAlignment::Right);
        status.setLineBreakMode(NSLineBreakMode::ByTruncatingTail);
        status.setContentHuggingPriority_forOrientation(1.0, NSLayoutConstraintOrientation::Horizontal);
        status.setContentCompressionResistancePriority_forOrientation(1.0, NSLayoutConstraintOrientation::Horizontal);
        let copy = unsafe { NSButton::buttonWithImage_target_action(&symbol("square.on.square"), Some(self), Some(sel!(copyAddress:)), mtm) };
        copy.setBordered(false);
        copy.setTag(i as NSInteger);
        copy.setToolTip(Some(&ns(&format!("{}: {}", self.t(T::Copy), t.copy_text()))));

        let stack = hstack(&[&dot, &name, &port, &status, &copy], mtm);
        stack.setSpacing(6.0);
        stack.setEdgeInsets(NSEdgeInsets { top: 0.0, left: 14.0, bottom: 0.0, right: 12.0 });
        stack.setAlignment(NSLayoutAttribute::CenterY);
        stack.setTranslatesAutoresizingMaskIntoConstraints(false);
        view.addSubview(&stack);
        for c in [
            stack.leadingAnchor().constraintEqualToAnchor(&view.leadingAnchor()),
            stack.trailingAnchor().constraintEqualToAnchor(&view.trailingAnchor()),
            stack.topAnchor().constraintEqualToAnchor(&view.topAnchor()),
            stack.bottomAnchor().constraintEqualToAnchor(&view.bottomAnchor()),
        ] {
            c.setActive(true);
        }
        item.setView(Some(&view));
        (item, Row { dot, status })
    }

    /// 줄 상태와 메뉴 막대 아이콘을 실제 상태에 맞춘다(타이머가 0.5초마다 호출).
    fn refresh(&self) {
        let entries = self.ivars().entries.borrow();
        let now = Instant::now();
        for (i, row) in self.ivars().rows.borrow().iter() {
            let Some(e) = entries.get(*i) else { continue };
            let (color, text) = match e.run.as_ref().map(|r| r.status()) {
                None => (NSColor::tertiaryLabelColor(), String::new()),
                Some(s) => (
                    match s {
                        Status::Connected => NSColor::systemGreenColor(),
                        Status::Connecting { .. } => NSColor::systemYellowColor(),
                        Status::Waiting { .. } => NSColor::systemRedColor(),
                    },
                    core::status_text(self.ivars().lang.get(), &s, now),
                ),
            };
            row.dot.setTextColor(Some(&color));
            if row.status.stringValue().to_string() != text {
                row.status.setStringValue(&ns(&text));
                row.status.setToolTip(Some(&ns(&text)));
            }
        }
        let on = |prod: bool| entries.iter().any(|e| e.run.is_some() && e.t.prod == prod);
        let icon: &'static [u8] = if on(true) {
            include_bytes!("../assets/menubar-prod.svg")
        } else if on(false) {
            include_bytes!("../assets/menubar-dev.svg")
        } else {
            include_bytes!("../assets/menubar-off.svg")
        };
        if self.ivars().icon.get() != icon {
            self.ivars().icon.set(icon);
            if let Some(b) = self.ivars().item.get().and_then(|i| i.button(self.mtm())) {
                b.setImage(Some(&svg_icon(icon)));
            }
        }
    }

    fn load_form(&self, t: Option<&Tunnel>) {
        let w = self.ivars().win.get().unwrap();
        let set = |f: &NSTextField, v: &str| f.setStringValue(&ns(v));
        let d = Tunnel {
            name: String::new(),
            prod: false,
            context: w.context.itemArray().firstObject().map(|i| i.title().to_string()).unwrap_or_default(),
            namespace: String::new(),
            target: String::new(),
            local_port: 0,
            remote_port: 0,
            url: String::new(),
        };
        let t = t.unwrap_or(&d);
        let port = |p: u16| if p == 0 { String::new() } else { p.to_string() };
        set(&w.paste, "");
        set(&w.name, &t.name);
        w.prod.setState(if t.prod { NSControlStateValueOn } else { NSControlStateValueOff });
        if !t.context.is_empty() {
            select_context(&w.context, &t.context);
        }
        set(&w.namespace, &t.namespace);
        set(&w.target, &t.target);
        set(&w.local, &port(t.local_port));
        set(&w.remote, &port(t.remote_port));
        set(&w.url, &t.url);
        set(&w.error, "");
        w.delete.setEnabled(self.ivars().selected.get().is_some());
    }

    fn open_settings(&self) {
        let mtm = self.mtm();
        let w = self.ivars().win.get_or_init(|| self.build_window());
        w.context.removeAllItems();
        for c in core::kube_contexts(&self.ivars().path) {
            w.context.addItemWithTitle(&ns(&c));
        }
        w.table.reloadData();
        unsafe { w.table.deselectAll(None) };
        self.ivars().selected.set(None);
        self.load_form(None);
        let app = NSApplication::sharedApplication(mtm);
        app.activate();
        w.window.makeKeyAndOrderFront(None);
    }

    fn build_window(&self) -> Win {
        let mtm = self.mtm();
        let me: Option<&AnyObject> = Some(self);
        let button = |title: &str, action: Sel| unsafe { NSButton::buttonWithTitle_target_action(&ns(title), me, Some(action), mtm) };

        let table = NSTableView::new(mtm);
        table.addTableColumn(&NSTableColumn::initWithIdentifier(NSTableColumn::alloc(mtm), &ns("name")));
        table.setHeaderView(None);
        unsafe {
            table.setDataSource(Some(ProtocolObject::from_ref(self)));
            table.setDelegate(Some(ProtocolObject::from_ref(self)));
        }
        let scroll = NSScrollView::new(mtm);
        scroll.setDocumentView(Some(&table));
        scroll.setHasVerticalScroller(true);
        scroll.setBorderType(NSBorderType::BezelBorder);
        scroll.widthAnchor().constraintEqualToConstant(200.0).setActive(true);
        scroll.heightAnchor().constraintGreaterThanOrEqualToConstant(200.0).setActive(true);
        let add = button("", sel!(add:));
        let list = hstack(&[&scroll, &add], mtm);
        list.setOrientation(NSUserInterfaceLayoutOrientation::Vertical);
        list.setAlignment(NSLayoutAttribute::Leading);

        let paste = field(FIELD_W - 70.0, mtm);
        paste.setPlaceholderString(Some(&ns("kubectl --context … port-forward svc/x 10000:80")));
        let name = field(FIELD_W, mtm);
        let prod = unsafe { NSButton::checkboxWithTitle_target_action(&ns(""), None, None, mtm) };
        let context = NSPopUpButton::new(mtm);
        context.widthAnchor().constraintEqualToConstant(FIELD_W).setActive(true);
        // 긴 context 이름(ARN)이 창 오른쪽 여백을 밀어내지 않게 잘라서 보여준다.
        context.setContentCompressionResistancePriority_forOrientation(1.0, NSLayoutConstraintOrientation::Horizontal);
        if let Some(c) = context.cell() {
            c.setLineBreakMode(NSLineBreakMode::ByTruncatingMiddle);
        }
        let namespace = field(FIELD_W, mtm);
        let target = field(FIELD_W, mtm);
        let local = field(90.0, mtm);
        let remote = field(90.0, mtm);
        let url = field(FIELD_W, mtm);
        url.setPlaceholderString(Some(&ns("http://dev-grafana.localhost:10000")));
        let error = label("", mtm);
        error.setTextColor(Some(&NSColor::systemRedColor()));
        let delete = button("", sel!(delete:));
        let save = button("", sel!(save:));
        let cancel = button("", sel!(cancel:));
        let fill = button("", sel!(fill:));
        save.setKeyEquivalent(&ns("\r"));
        let spacer = NSView::new(mtm);
        spacer.setContentHuggingPriority_forOrientation(1.0, NSLayoutConstraintOrientation::Horizontal);
        let buttons = hstack(&[&delete, &spacer, &cancel, &save], mtm);
        buttons.widthAnchor().constraintEqualToConstant(FIELD_W).setActive(true);
        let paste_row = hstack(&[&paste, &fill], mtm);

        let empty = NSGridCell::emptyContentView(mtm);
        let mut labels = Vec::new();
        let rows: Vec<Retained<NSArray<NSView>>> = [
            (T::Paste, &*paste_row as &NSView),
            (T::Name, &name),
            (T::Prod, &prod),
            (T::Context, &context),
            (T::Namespace, &namespace),
            (T::Target, &target),
            (T::LocalPort, &local),
            (T::RemotePort, &remote),
            (T::UrlOptional, &url),
        ]
        .into_iter()
        .map(|(k, v)| {
            let l = label("", mtm);
            let row = NSArray::from_slice(&[&*l as &NSView, v]);
            labels.push((l, k));
            row
        })
        .chain([NSArray::from_slice(&[&*empty, &*error as &NSView]), NSArray::from_slice(&[&*empty, &*buttons as &NSView])])
        .collect();
        let grid = NSGridView::gridViewWithViews(&NSArray::from_retained_slice(&rows), mtm);
        grid.setRowSpacing(8.0);
        grid.setColumnSpacing(10.0);
        grid.setRowAlignment(NSGridRowAlignment::FirstBaseline);
        grid.columnAtIndex(0).setXPlacement(NSGridCellPlacement::Trailing);

        let language = NSPopUpButton::initWithFrame_pullsDown(NSPopUpButton::alloc(mtm), NSRect::ZERO, false);
        // 같은 제목은 하나로 합쳐지므로 임시 제목을 다르게 넣고, relabel에서 바꾼다.
        for i in 0..3 {
            language.addItemWithTitle(&ns(&i.to_string()));
        }
        language.selectItemAtIndex(LANG_PREFS.iter().position(|p| *p == lang_pref()).unwrap_or(0) as NSInteger);
        unsafe {
            language.setTarget(Some(self));
            language.setAction(Some(sel!(language:)));
        }
        let lang_label = label("", mtm);
        labels.push((lang_label.clone(), T::Language));
        let lang_row = hstack(&[&*lang_label as &NSView, &language], mtm);

        let tunnels = hstack(&[&list, &grid], mtm);
        tunnels.setAlignment(NSLayoutAttribute::Top);
        tunnels.setSpacing(20.0);
        // 목록 아래 추가 버튼을 오른쪽 저장 버튼 줄과 맞춘다.
        list.bottomAnchor().constraintEqualToAnchor(&grid.bottomAnchor()).setActive(true);
        grid.bottomAnchor().constraintEqualToAnchor(&tunnels.bottomAnchor()).setActive(true);
        let general = hstack(&[&lang_row], mtm);
        general.setOrientation(NSUserInterfaceLayoutOrientation::Vertical);
        general.setAlignment(NSLayoutAttribute::Leading);

        // 두 페이지를 같은 자리에 겹쳐 두고 하나만 보인다. 크기는 터널 페이지가 정한다.
        let pages_view = NSView::new(mtm);
        let pages: Vec<Retained<NSView>> = vec![Retained::into_super(tunnels), Retained::into_super(general)];
        for (i, p) in pages.iter().enumerate() {
            p.setTranslatesAutoresizingMaskIntoConstraints(false);
            pages_view.addSubview(p);
            p.topAnchor().constraintEqualToAnchor(&pages_view.topAnchor()).setActive(true);
            p.leadingAnchor().constraintEqualToAnchor(&pages_view.leadingAnchor()).setActive(true);
            if i == 0 {
                p.trailingAnchor().constraintEqualToAnchor(&pages_view.trailingAnchor()).setActive(true);
                p.bottomAnchor().constraintEqualToAnchor(&pages_view.bottomAnchor()).setActive(true);
            }
        }

        let tabs: Vec<Retained<NSButton>> = ["point.3.connected.trianglepath.dotted", "gearshape"]
            .iter()
            .enumerate()
            .map(|(i, sym)| {
                let b = button("", sel!(tab:));
                b.setImage(Some(&symbol(sym)));
                b.setImagePosition(NSCellImagePosition::ImageLeading);
                b.setAlignment(NSTextAlignment::Left);
                b.setButtonType(NSButtonType::PushOnPushOff);
                b.setBezelStyle(NSBezelStyle::AccessoryBarAction);
                b.setTag(i as NSInteger);
                b.widthAnchor().constraintEqualToConstant(130.0).setActive(true);
                b
            })
            .collect();
        let sidebar = hstack(&tabs.iter().map(|b| &**b as &NSView).collect::<Vec<_>>(), mtm);
        sidebar.setOrientation(NSUserInterfaceLayoutOrientation::Vertical);
        sidebar.setAlignment(NSLayoutAttribute::Leading);
        sidebar.setSpacing(4.0);
        let divider = NSBox::new(mtm);
        divider.setBoxType(NSBoxType::Separator);
        divider.widthAnchor().constraintEqualToConstant(1.0).setActive(true);

        // 스택 뷰는 Top 정렬일 때 높이 계산에서 여백이 빠져 창이 잘린다. 앵커로 직접 고정한다.
        let content = NSView::new(mtm);
        let m = 20.0;
        for v in [&*sidebar as &NSView, &divider, &pages_view] {
            v.setTranslatesAutoresizingMaskIntoConstraints(false);
            content.addSubview(v);
            v.topAnchor().constraintEqualToAnchor_constant(&content.topAnchor(), m).setActive(true);
        }
        sidebar.leadingAnchor().constraintEqualToAnchor_constant(&content.leadingAnchor(), m).setActive(true);
        divider.leadingAnchor().constraintEqualToAnchor_constant(&sidebar.trailingAnchor(), m).setActive(true);
        divider.bottomAnchor().constraintEqualToAnchor_constant(&content.bottomAnchor(), -m).setActive(true);
        pages_view.leadingAnchor().constraintEqualToAnchor_constant(&divider.trailingAnchor(), m).setActive(true);
        pages_view.trailingAnchor().constraintEqualToAnchor_constant(&content.trailingAnchor(), -m).setActive(true);
        pages_view.bottomAnchor().constraintEqualToAnchor_constant(&content.bottomAnchor(), -m).setActive(true);

        let window = unsafe {
            NSWindow::initWithContentRect_styleMask_backing_defer(
                NSWindow::alloc(mtm),
                NSRect::new(NSPoint::ZERO, NSSize::new(640.0, 420.0)),
                NSWindowStyleMask::Titled | NSWindowStyleMask::Closable,
                NSBackingStoreType::Buffered,
                false,
            )
        };
        unsafe { window.setReleasedWhenClosed(false) };
        window.setContentView(Some(&content));
        let buttons = vec![(tabs[0].clone(), T::TabTunnels), (tabs[1].clone(), T::TabGeneral), (add, T::Add), (prod.clone(), T::ShowInProd), (delete.clone(), T::Delete), (save, T::Save), (cancel, T::Cancel), (fill, T::Fill)];
        let w = Win { window, table, paste, name, prod, context, namespace, target, local, remote, url, error, delete, language, tabs, pages, labels, buttons };
        self.relabel(&w);
        self.show_tab(&w, 0);
        w.window.center();
        w
    }

    fn show_tab(&self, w: &Win, i: usize) {
        for (j, (b, p)) in w.tabs.iter().zip(&w.pages).enumerate() {
            b.setState(if i == j { NSControlStateValueOn } else { NSControlStateValueOff });
            p.setHidden(i != j);
        }
    }

    /// 설정 창 문자열을 현재 언어로 다시 붙인다.
    fn relabel(&self, w: &Win) {
        w.window.setTitle(&ns(self.t(T::WindowTitle)));
        for (l, k) in &w.labels {
            l.setStringValue(&ns(self.t(*k)));
        }
        for (b, k) in &w.buttons {
            b.setTitle(&ns(self.t(*k)));
        }
        for (i, k) in [T::System, T::Korean, T::English].into_iter().enumerate() {
            if let Some(item) = w.language.itemAtIndex(i as NSInteger) {
                item.setTitle(&ns(self.t(k)));
            }
        }
        w.target.setPlaceholderString(Some(&ns(self.t(T::TargetPlaceholder))));
        w.error.setStringValue(&ns(""));
        if let Some(v) = w.window.contentView() {
            w.window.setContentSize(v.fittingSize());
        }
    }
}

/// 메뉴 막대 앱에도 ⌘C/⌘V 등이 동작하도록 보이지 않는 편집 메뉴를 단다.
fn edit_menu(lang: Lang, mtm: MainThreadMarker) -> Retained<NSMenu> {
    let main = NSMenu::new(mtm);
    let edit = NSMenu::new(mtm);
    for (title, action, key) in [
        (T::Undo, sel!(undo:), "z"),
        (T::Cut, sel!(cut:), "x"),
        (T::Copy, sel!(copy:), "c"),
        (T::Paste, sel!(paste:), "v"),
        (T::SelectAll, sel!(selectAll:), "a"),
        (T::Close, sel!(performClose:), "w"),
    ] {
        let item = unsafe { NSMenuItem::initWithTitle_action_keyEquivalent(NSMenuItem::alloc(mtm), &ns(t(lang, title)), Some(action), &ns(key)) };
        edit.addItem(&item);
    }
    let top = NSMenuItem::new(mtm);
    top.setSubmenu(Some(&edit));
    main.addItem(&top);
    main
}

fn main() {
    let mtm = MainThreadMarker::new().unwrap();
    let app = NSApplication::sharedApplication(mtm);
    app.setActivationPolicy(NSApplicationActivationPolicy::Accessory);
    app.setMainMenu(Some(&edit_menu(current_lang(), mtm)));

    let delegate = Delegate::new(mtm);
    app.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
    let item = NSStatusBar::systemStatusBar().statusItemWithLength(NSVariableStatusItemLength);
    let _ = delegate.ivars().item.set(item);
    delegate.rebuild_menu();

    let timer = unsafe { NSTimer::timerWithTimeInterval_target_selector_userInfo_repeats(0.5, &delegate, sel!(tick:), None, true) };
    unsafe { NSRunLoop::mainRunLoop().addTimer_forMode(&timer, NSRunLoopCommonModes) };

    // 검증용 디버그 경로: TUNNELBAR_AUTOSTART=<로컬포트>로 해당 터널을 메뉴 클릭과 같은 함수로 켠다.
    if let Ok(p) = std::env::var("TUNNELBAR_AUTOSTART") {
        let i = delegate.ivars().entries.borrow().iter().position(|e| e.t.local_port.to_string() == p);
        if let Some(i) = i {
            delegate.toggle(i);
        }
    }
    // TUNNELBAR_OPEN=settings|menu: 스크린샷용으로 설정 창이나 메뉴를 연다.
    match std::env::var("TUNNELBAR_OPEN").as_deref() {
        Ok("settings") => delegate.open_settings(),
        Ok("menu") => {
            let b = delegate.ivars().item.get().and_then(|i| i.button(mtm)).unwrap();
            let none: Option<&AnyObject> = None;
            let _: () = unsafe { msg_send![&*b, performSelector: sel!(performClick:), withObject: none, afterDelay: 1.0f64] };
        }
        _ => {}
    }
    app.run();
}
