//! Super term: a native terminal (libghostty-vt) with an editor pane summoned from the shell. UI: GPUI.
mod ctl;
mod pty;
mod term;
mod vt;

use ctl::Cmd;
use gpui::{prelude::*, *};
use gpui_platform::application;
use term::{Term, ACCENT};

fn usage() -> String {
    "usage: superterm            run the app\n       superterm open FILE  open FILE in the editor pane (inside a superterm shell)\n       superterm send TEXT  type TEXT into the terminal (escapes: \\n \\r \\t \\e)".into()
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
        ["send", t] => ctl::client(&format!("send {t}")),
        _ => Err(usage()),
    };
    if let Err(e) = res {
        eprintln!("superterm: {e}");
        std::process::exit(1);
    }
}

/// Placeholder editor pane: file tabs plus the top of the active file as plain text.
struct Editor {
    /// `(path, contents)` per tab.
    tabs: Vec<(String, String)>,
    active: usize,
}

/// Root view: terminal on the left, editor pane on the right once a file is opened.
struct Root {
    term: Term,
    editor: Editor,
    term_focus: FocusHandle,
    editor_focus: FocusHandle,
}

impl Root {
    fn open(&mut self, path: &std::path::Path) -> std::io::Result<()> {
        let text = std::fs::read_to_string(path)?;
        let name = path.to_string_lossy().into_owned();
        match self.editor.tabs.iter().position(|t| t.0 == name) {
            Some(i) => {
                self.editor.tabs[i].1 = text;
                self.editor.active = i;
            }
            None => {
                self.editor.tabs.push((name, text));
                self.editor.active = self.editor.tabs.len() - 1;
            }
        }
        Ok(())
    }

    fn editor_keys(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let m = ev.keystroke.modifiers;
        let n = self.editor.tabs.len();
        match ev.keystroke.key.as_str() {
            "w" if m.control || m.platform => {
                self.editor.tabs.remove(self.editor.active);
                self.editor.active = self.editor.active.min(n.saturating_sub(2));
                if n == 1 {
                    self.term_focus.focus(window, cx);
                }
            }
            "pageup" if m.control => self.editor.active = (self.editor.active + n - 1) % n,
            "pagedown" if m.control => self.editor.active = (self.editor.active + 1) % n,
            _ => return,
        }
        cx.notify();
    }
}

impl Render for Root {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let has_editor = !self.editor.tabs.is_empty();
        let size = window.viewport_size();
        let term_w = if has_editor { size.width / 2. } else { size.width };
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
                if ev.keystroke.key == "f6" && !this.editor.tabs.is_empty() {
                    this.editor_focus.focus(window, cx);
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
        if !has_editor {
            return root;
        }
        let ed = &self.editor;
        let tabs = ed.tabs.iter().enumerate().map(|(i, (p, _))| {
            let name = p.rsplit('/').next().unwrap_or(p).to_string();
            div()
                .px_3()
                .py_1()
                .text_color(rgb(if i == ed.active { 0xf0f0f0 } else { 0xb0b0b0 }))
                .bg(rgb(if i == ed.active { 0x3c3c3c } else { 0x2b2b2b }))
                .child(name)
        });
        let body = ed.tabs[ed.active].1.lines().take(80).map(|l| div().h(px(18.)).child(l.to_string()));
        root.child(
            div()
                .id("editor")
                .track_focus(&self.editor_focus)
                .on_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
                    if ev.keystroke.key == "f6" {
                        this.term_focus.focus(window, cx);
                    } else {
                        this.editor_keys(ev, window, cx);
                    }
                }))
                .on_click(cx.listener(|this, _, window, cx| this.editor_focus.focus(window, cx)))
                .flex_col()
                .flex()
                .w(size.width - term_w)
                .h_full()
                .border_t_3()
                .border_color(if editor_focused { rgb(ACCENT) } else { rgb(0x2b2b2b) })
                .text_color(rgb(0xd4d4d4))
                .child(div().flex().bg(rgb(0x2b2b2b)).children(tabs))
                .child(
                    div()
                        .flex_col()
                        .flex()
                        .p_2()
                        .font_family(term::FONT)
                        .child("[placeholder editor: read-only text preview]")
                        .children(body),
                ),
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
                    cx.spawn(async move |this: WeakEntity<Root>, cx| {
                        while let Ok(cmd) = rx.recv().await {
                            let _ = this.update(cx, |this, cx| {
                                match cmd {
                                    Cmd::Open(p) => {
                                        if let Err(e) = this.open(&p) {
                                            eprintln!("superterm: {}: {e}", p.display());
                                        }
                                    }
                                    Cmd::Send(b) => this.term.send(&b),
                                }
                                cx.notify();
                            });
                        }
                    })
                    .detach();
                    cx.spawn(async move |this: WeakEntity<Root>, cx| {
                        while let Ok(bytes) = out_rx.recv().await {
                            let _ = this.update(cx, |this, cx| {
                                this.term.feed(&bytes);
                                cx.notify();
                            });
                        }
                        let _ = cx.update(|cx| cx.quit());
                    })
                    .detach();
                    Root {
                        term: Term::new(pty, cx).expect("libghostty-vt init failed"),
                        editor: Editor { tabs: vec![], active: 0 },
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
