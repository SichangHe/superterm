//! Super term: a native terminal (libghostty-vt) with an editor pane summoned from the shell.
mod ctl;
mod editor;
mod pty;
mod term;
mod vt;

use ctl::Cmd;
use gtk::gdk::{keys::constants as k, ModifierType};
use gtk::glib::Propagation;
use gtk::prelude::*;

const CSS: &str = "textview, textview text { background: #1e1e1e; color: #d4d4d4; font-family: 'DejaVu Sans Mono'; font-size: 11pt; }
notebook header { background: #2b2b2b; border-bottom: 3px solid #2b2b2b; }
notebook.active header { border-bottom-color: #3794ff; }
notebook tab label { color: #f0f0f0; font-weight: bold; }
notebook tab:not(:checked) label { color: #b0b0b0; }
notebook tab:checked { background: #3c3c3c; }";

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

// 🧑 "Terminal plus editor experience. ... the inverse of, VS Code, and still be native."
// Terminal is the main surface; the editor pane appears only when a shell asks for a file.
fn run() -> Result<(), String> {
    gtk::init().map_err(|e| e.to_string())?;
    let css = gtk::CssProvider::new();
    css.load_from_data(CSS.as_bytes())
        .map_err(|e| e.to_string())?;
    let screen = gtk::gdk::Screen::default().ok_or("no display")?;
    gtk::StyleContext::add_provider_for_screen(
        &screen,
        &css,
        gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
    );

    let sock = ctl::sock_path();
    let term = term::Term::new(&sock)?;
    let editor = editor::Editor::new();
    let paned = gtk::Paned::new(gtk::Orientation::Horizontal);
    paned.pack1(&term.area, true, false);
    paned.pack2(&editor.nb, true, false);
    let win = gtk::Window::new(gtk::WindowType::Toplevel);
    win.set_title("Super term");
    win.set_default_size(1280, 720);
    win.add(&paned);
    win.show_all();
    editor.nb.hide();
    term.area.grab_focus();

    let show_editor = {
        let (paned, ed) = (paned.clone(), editor.clone());
        move || {
            if !ed.nb.is_visible() {
                ed.nb.show();
                paned.set_position(paned.allocated_width() / 2);
            }
        }
    };
    let (t, ed) = (term.clone(), editor.clone());
    ctl::listen(&sock, move |cmd| match cmd {
        Cmd::Open(p) => match ed.open(&p) {
            Ok(()) => show_editor(),
            Err(e) => eprintln!("superterm: {e}"),
        },
        Cmd::Send(b) => t.send(&b),
    })
    .map_err(|e| format!("{}: {e}", sock.display()))?;

    // F6 swaps focus; Ctrl+PageUp/PageDown switch tabs (the unfocusable notebook can't); Ctrl+S saves and Ctrl+W closes the current editor tab.
    let (t, ed) = (term.clone(), editor.clone());
    win.connect_key_press_event(move |w, ev| {
        let ctrl = ev.state().contains(ModifierType::CONTROL_MASK);
        let in_editor = w.focused_widget().is_some_and(|f| f.is_ancestor(&ed.nb));
        match ev.keyval() {
            k::F6 if ed.nb.is_visible() && in_editor => t.area.grab_focus(),
            k::F6 if ed.nb.is_visible() => ed.focus_current(),
            k::s if ctrl && in_editor => {
                if let Err(e) = ed.save() {
                    eprintln!("superterm: {e}");
                }
            }
            k::Page_Up if ctrl && in_editor => ed.nb.prev_page(),
            k::Page_Down if ctrl && in_editor => ed.nb.next_page(),
            k::w if ctrl && in_editor => {
                if !ed.close_current() {
                    ed.nb.hide();
                    t.area.grab_focus();
                }
            }
            _ => return Propagation::Proceed,
        }
        Propagation::Stop
    });
    let nb = editor.nb.clone();
    win.connect_set_focus(move |_, f| {
        let ctx = nb.style_context();
        if f.is_some_and(|f| f.is_ancestor(&nb)) {
            ctx.add_class("active");
        } else {
            ctx.remove_class("active");
        }
    });
    win.connect_destroy(|_| gtk::main_quit());
    gtk::main();
    let _ = std::fs::remove_file(&sock);
    Ok(())
}
