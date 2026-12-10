//! Editor pane: a tabbed set of plain-text buffers backed by files.
use gtk::prelude::*;
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;

struct Tab {
    path: PathBuf,
    buf: gtk::TextBuffer,
}

pub struct Editor {
    pub nb: gtk::Notebook,
    tabs: RefCell<Vec<Tab>>,
}

fn title(path: &Path, modified: bool) -> String {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    if modified {
        format!("{name} ●")
    } else {
        name
    }
}

impl Editor {
    pub fn new() -> Rc<Editor> {
        let nb = gtk::Notebook::new();
        nb.set_scrollable(true);
        Rc::new(Editor {
            nb,
            tabs: RefCell::new(vec![]),
        })
    }

    /// Opens `path` (empty buffer if it does not exist yet) or focuses its tab.
    pub fn open(&self, path: &Path) -> Result<(), String> {
        let existing = self.tabs.borrow().iter().position(|t| t.path == path);
        let idx = match existing {
            Some(i) => i,
            None => self.add_tab(path)?,
        };
        self.nb.set_current_page(Some(idx as u32));
        if let Some(view) = self
            .nb
            .nth_page(Some(idx as u32))
            .and_then(|p| p.downcast::<gtk::ScrolledWindow>().ok())
            .and_then(|s| s.child())
        {
            view.grab_focus();
        }
        Ok(())
    }

    fn add_tab(&self, path: &Path) -> Result<usize, String> {
        let text = match std::fs::read_to_string(path) {
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
            Err(e) => return Err(format!("{}: {e}", path.display())),
        };
        let buf = gtk::TextBuffer::new(None::<&gtk::TextTagTable>);
        buf.set_text(&text);
        buf.set_modified(false);
        let view = gtk::TextView::with_buffer(&buf);
        view.set_monospace(true);
        view.set_left_margin(8);
        let page = gtk::ScrolledWindow::builder().child(&view).build();
        let label = gtk::Label::new(Some(&title(path, false)));
        let (p, l) = (path.to_owned(), label.clone());
        buf.connect_modified_changed(move |b| l.set_text(&title(&p, b.is_modified())));
        page.show_all();
        let idx = self.nb.append_page(&page, Some(&label)) as usize;
        self.nb.set_tab_reorderable(&page, true);
        self.tabs.borrow_mut().push(Tab {
            path: path.to_owned(),
            buf,
        });
        Ok(idx)
    }

    fn current(&self) -> Option<usize> {
        self.nb.current_page().map(|p| p as usize)
    }

    pub fn save(&self) -> Result<(), String> {
        let tabs = self.tabs.borrow();
        let t = self
            .current()
            .and_then(|i| tabs.get(i))
            .ok_or("no open file")?;
        let (a, b) = t.buf.bounds();
        std::fs::write(
            &t.path,
            t.buf.text(&a, &b, true).unwrap_or_default().as_str(),
        )
        .map_err(|e| format!("{}: {e}", t.path.display()))?;
        t.buf.set_modified(false);
        Ok(())
    }

    /// Closes the current tab without saving; returns whether any tab remains.
    pub fn close_current(&self) -> bool {
        if let Some(i) = self.current() {
            self.tabs.borrow_mut().remove(i);
            self.nb.remove_page(Some(i as u32));
        }
        !self.tabs.borrow().is_empty()
    }
}
