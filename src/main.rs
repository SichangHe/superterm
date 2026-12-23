//! Super term: a native terminal (libghostty-vt) with an editor pane summoned from the shell. UI: GPUI.
mod ctl;
mod doc;
mod docview;
mod editor;
mod layout;
mod pty;
mod term;
mod vt;

use ctl::Cmd;
use docview::{DocEvent, DocView};
use editor::{Editor, KeyResult};
use gpui::{prelude::*, *};
use gpui_platform::application;
use term::{Term, ACCENT};

fn usage() -> String {
    "usage: superterm            run the app\n       superterm open FILE  open FILE in the editor pane (inside a superterm shell)\n       superterm view FILE  show a Markdown or HTML FILE as a document: links, checkboxes\n       superterm send TEXT  type TEXT into the terminal (escapes: \\n \\r \\t \\e)".into()
}

/// Resolves a user-given path against the current dir without requiring it to exist.
fn absolute(p: &str) -> Result<String, String> {
    let cwd = std::env::current_dir().map_err(|e| e.to_string())?;
    Ok(cwd.join(p).to_string_lossy().into_owned())
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let res = match args.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        [] => run(),
        ["open", f] => absolute(f).and_then(|f| ctl::client(&format!("open {f}"))),
        ["view", f] => absolute(f).and_then(|f| ctl::client(&format!("view {f}"))),
        ["send", t] => ctl::client(&format!("send {t}")),
        _ => Err(usage()),
    };
    if let Err(e) = res {
        eprintln!("superterm: {e}");
        std::process::exit(1);
    }
}

/// Root view: terminal on the left; on the right the editor or a document, once one is opened.
struct Root {
    term: Term,
    editor: Editor,
    doc: Option<Entity<DocView>>,
    /// The document covers the editor (it also shows when the editor is empty).
    doc_front: bool,
    term_focus: FocusHandle,
    editor_focus: FocusHandle,
}

impl Root {
    fn open(&mut self, path: &std::path::Path) -> std::io::Result<()> {
        self.editor.open(&path.to_string_lossy())?;
        self.doc_front = false;
        Ok(())
    }

    // 🧑 "Render documents nicely in. Something like an HTML. But that that can also be interacted with."
    fn view_doc(&mut self, path: &std::path::Path, window: &mut Window, cx: &mut Context<Self>) {
        match &self.doc {
            Some(d) => d.update(cx, |d, cx| {
                if d.path == docview::canonical(path) { d.reload() } else { d.go(path, "") }
                cx.notify();
            }),
            None => {
                let doc = cx.new(|cx| DocView::open(path, cx.focus_handle()));
                cx.subscribe_in(&doc, window, Self::doc_event).detach();
                self.doc = Some(doc);
            }
        }
        self.doc_front = true;
    }

    fn doc_event(&mut self, doc: &Entity<DocView>, ev: &DocEvent, window: &mut Window, cx: &mut Context<Self>) {
        match ev {
            DocEvent::Close => {
                self.doc = None;
                self.focus_side(window, cx);
            }
            DocEvent::Edit(path) => match self.open(path) {
                Ok(()) => self.editor_focus.focus(window, cx),
                Err(e) => doc.update(cx, |d, _| d.status = format!("{}: {e}", path.display())),
            },
            DocEvent::Toggle(ix) => {
                doc.update(cx, |_, cx| cx.notify());
                let path = doc.read(cx).path.clone();
                let tab = self.editor.tabs.iter().position(|t| docview::canonical(t.path.as_ref()) == path);
                if tab.is_some_and(|t| self.editor.tabs[t].dirty()) {
                    doc.update(cx, |d, _| d.status = "unsaved edits in the editor: save them first".into());
                } else {
                    let flipped = doc.update(cx, |d, _| d.toggle(*ix).map(|(at, mark)| (d.line_col(at), mark)));
                    if let (Some(t), Some((at, mark))) = (tab, flipped) {
                        if !self.editor.tabs[t].flip_mark(at, mark) {
                            if let Err(e) = self.editor.reload(t) {
                                self.editor.status = e.to_string();
                            }
                        }
                    }
                }
            }
        }
        cx.notify();
    }

    fn shown_doc(&self) -> Option<&Entity<DocView>> {
        self.doc.as_ref().filter(|_| self.doc_front || self.editor.tabs.is_empty())
    }

    /// Focuses the right pane, or the terminal if there is none.
    fn focus_side(&self, window: &mut Window, cx: &mut Context<Self>) {
        match self.shown_doc() {
            Some(d) => d.read(cx).focus.clone().focus(window, cx),
            None if self.editor.tabs.is_empty() => self.term_focus.focus(window, cx),
            None => self.editor_focus.focus(window, cx),
        }
    }
}

impl Render for Root {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let doc = self.shown_doc().cloned();
        let has_editor = !self.editor.tabs.is_empty();
        let size = window.viewport_size();
        let term_w = if has_editor || doc.is_some() { size.width / 2. } else { size.width };
        let term_focused = self.term_focus.is_focused(window);
        let editor_focused = self.editor_focus.is_focused(window);
        let mut term = div()
            .id("term")
            .track_focus(&self.term_focus)
            .w(term_w)
            .h_full()
            .border_t_3()
            .border_color(if term_focused { rgb(ACCENT) } else { rgb(0x1e1e1e) })
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
                if ev.keystroke.key == "f6" && (this.doc.is_some() || !this.editor.tabs.is_empty()) {
                    this.focus_side(window, cx);
                } else {
                    this.term.key_down(&ev.keystroke, ev.is_held, cx);
                }
                cx.notify();
            }))
            .on_scroll(cx.listener(|this, ev: &ScrollEvent, window, cx| {
                let lines = ev.delta.pixel_delta(this.term.cell_h(window)).y / this.term.cell_h(window);
                this.term.scroll(lines, ev, window);
                cx.notify();
            }))
            .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, window, cx| {
                this.term.mouse_move(ev, window);
                cx.notify();
            }))
            .on_click(cx.listener(|this, _, window, cx| this.term_focus.focus(window, cx)))
            .child(self.term.view(term_w, size.height, window, cx));
        for button in [MouseButton::Left, MouseButton::Right, MouseButton::Middle] {
            term = term
                .on_mouse_down(button, cx.listener(|this, ev: &MouseDownEvent, window, cx| {
                    this.term.mouse_down(ev, window, cx);
                    cx.notify();
                }))
                .on_mouse_up(button, cx.listener(|this, ev: &MouseUpEvent, window, cx| {
                    this.term.mouse_up(ev, window, cx);
                    cx.notify();
                }))
                .on_mouse_up_out(button, cx.listener(|this, ev: &MouseUpEvent, window, cx| {
                    this.term.mouse_up(ev, window, cx);
                    cx.notify();
                }));
        }
        let root = div().flex().size_full().bg(rgb(0x1e1e1e)).child(term);
        if let Some(doc) = doc {
            return root.child(
                div()
                    .w(size.width - term_w)
                    .h_full()
                    .on_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
                        if ev.keystroke.key == "f6" {
                            this.term_focus.focus(window, cx);
                        }
                    }))
                    .child(doc),
            );
        }
        if !has_editor {
            return root;
        }
        let body = self.editor.view(editor_focused, window);
        let ed = &self.editor;
        let dirty_active = ed.tabs[ed.active].dirty();
        let tabs = ed.tabs.iter().enumerate().map(|(i, t)| {
            let name = t.path.rsplit('/').next().unwrap_or(&t.path);
            div()
                .px_3()
                .py_1()
                .text_color(rgb(if i == ed.active { 0xf0f0f0 } else { 0xb0b0b0 }))
                .bg(rgb(if i == ed.active { 0x3c3c3c } else { 0x2b2b2b }))
                .child(format!("{name}{}", if t.dirty() { " \u{25cf}" } else { "" }))
        });
        let status = if ed.status.is_empty() && dirty_active { "modified".to_string() } else { ed.status.clone() };
        root.child(
            div()
                .id("editor")
                .track_focus(&self.editor_focus)
                .on_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
                    if ev.keystroke.key == "f6" {
                        this.term_focus.focus(window, cx);
                    } else {
                        match this.editor.key(ev, cx) {
                            KeyResult::Emptied => {
                                if let Some(d) = &this.doc {
                                    d.update(cx, |d, _| d.reload());
                                }
                                this.focus_side(window, cx);
                            }
                            KeyResult::Ignored => return,
                            KeyResult::Handled => {}
                        }
                    }
                    cx.notify();
                }))
                .on_scroll(cx.listener(|this, ev: &ScrollEvent, _, cx| {
                    this.editor.scroll(ev);
                    cx.notify();
                }))
                .on_mouse_down(MouseButton::Left, cx.listener(|this, ev: &MouseDownEvent, window, cx| {
                    this.editor_focus.focus(window, cx);
                    this.editor.mouse_down(ev, window);
                    cx.notify();
                }))
                .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, window, cx| {
                    this.editor.mouse_move(ev, window);
                    cx.notify();
                }))
                .flex_col()
                .flex()
                .w(size.width - term_w)
                .h_full()
                .border_t_3()
                .border_color(if editor_focused { rgb(ACCENT) } else { rgb(0x2b2b2b) })
                .text_color(rgb(0xd4d4d4))
                .child(
                    div()
                        .flex()
                        .bg(rgb(0x2b2b2b))
                        .children(tabs)
                        .child(div().px_3().py_1().text_color(rgb(0x9cdcfe)).child(status)),
                )
                .child(div().flex_1().child(body)),
        )
    }
}

// 🧑 "Terminal plus editor experience. ... the inverse of, VS Code, and still be native."
// Terminal is the main surface; the editor pane appears only when a shell asks for a file.
fn run() -> Result<(), String> {
    let sock = ctl::sock_path();
    let rx = ctl::listen(&sock).map_err(|e| format!("{}: {e}", sock.display()))?;
    let (pty, out_rx) = pty::Pty::spawn(80, 24, &sock)
        .map(|p| (p, term::spawn_reader(p)))
        .map_err(|e| format!("pty: {e}"))?;
    application().run(move |cx: &mut App| {
        let bounds = Bounds::centered(None, size(px(1280.), px(720.)), cx);
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                ..Default::default()
            },
            move |window, cx| {
                cx.new(|cx| {
                    let term_focus = cx.focus_handle();
                    term_focus.focus(window, cx);
                    cx.spawn_in(window, async move |this: WeakEntity<Root>, cx| {
                        while let Ok(cmd) = rx.recv().await {
                            let _ = this.update_in(cx, |this, window, cx| {
                                let in_term = this.term_focus.is_focused(window);
                                match cmd {
                                    Cmd::Open(p) => {
                                        if let Err(e) = this.open(&p) {
                                            eprintln!("superterm: {}: {e}", p.display());
                                        }
                                    }
                                    Cmd::View(p) => this.view_doc(&p, window, cx),
                                    Cmd::Send(b) => this.term.send(&b),
                                }
                                if !in_term {
                                    this.focus_side(window, cx); // the focused pane may just have been covered
                                }
                                cx.notify();
                            });
                        }
                    })
                    .detach();
                    cx.spawn(async move |this: WeakEntity<Root>, cx| {
                        while let Ok(bytes) = out_rx.recv().await {
                            let _ = this.update(cx, |this, cx| {
                                for t in this.term.feed(&bytes) {
                                    cx.write_to_clipboard(gpui::ClipboardItem::new_string(t));
                                }
                                cx.notify();
                            });
                        }
                        let _ = cx.update(|cx| cx.quit());
                    })
                    .detach();
                    Root {
                        term: Term::new(pty, cx).expect("libghostty-vt init failed"),
                        editor: Editor::new(),
                        doc: None,
                        doc_front: false,
                        term_focus,
                        editor_focus: cx.focus_handle(),
                    }
                })
            },
        )
        .detach_and_log_err(cx);
        cx.activate(true);
    });
    let _ = std::fs::remove_file(&sock);
    Ok(())
}
