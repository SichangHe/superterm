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

/// Focuses the text view inside a tab page.
fn focus_view(page: &gtk::Widget) {
    if let Some(view) = page
        .downcast_ref::<gtk::ScrolledWindow>()
        .and_then(|s| s.child())
    {
        view.grab_focus();
    }
}

impl Editor {
    pub fn new() -> Rc<Editor> {
        let nb = gtk::Notebook::new();
        nb.set_scrollable(true);
        // Tab headers must never hold focus: keys belong to the text view.
        nb.set_can_focus(false);
        let ed = Rc::new(Editor {
            nb,
            tabs: RefCell::new(vec![]),
        });
        // The signal fires before the page is current; focus once it is.
        ed.nb.connect_switch_page(|nb, _, _| {
            let nb = nb.clone();
            gtk::glib::idle_add_local_once(move || {
                if let Some(page) = nb.current_page().and_then(|i| nb.nth_page(Some(i))) {
                    focus_view(&page);
                }
            });
        });
        ed
    }

    /// Opens `path` (empty buffer if it does not exist yet) or focuses its tab.
    pub fn open(&self, path: &Path) -> Result<(), String> {
        let existing = self.tabs.borrow().iter().position(|t| t.path == path);
        let idx = match existing {
            Some(i) => i,
            None => self.add_tab(path)?,
        };
        self.nb.set_current_page(Some(idx as u32));
        self.focus_current();
        Ok(())
    }

    /// Moves keyboard focus to the current tab's text view.
    pub fn focus_current(&self) {
        if let Some(page) = self
            .current()
            .and_then(|i| self.nb.nth_page(Some(i as u32)))
        {
            focus_view(&page);
        }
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

    /// Closes the current tab, asking first if it has unsaved edits; returns whether any tab remains.
    pub fn close_current(&self) -> bool {
        if let Some(i) = self.current() {
            let (path, modified) = {
                let t = &self.tabs.borrow()[i];
                (t.path.clone(), t.buf.is_modified())
            };
            if modified && !self.confirm_discard(&path) {
                return true;
            }
            self.tabs.borrow_mut().remove(i);
            self.nb.remove_page(Some(i as u32));
        }
        !self.tabs.borrow().is_empty()
    }

    fn confirm_discard(&self, path: &Path) -> bool {
        let win = self
            .nb
            .toplevel()
            .and_then(|w| w.downcast::<gtk::Window>().ok());
        let dlg = gtk::MessageDialog::new(
            win.as_ref(),
            gtk::DialogFlags::MODAL,
            gtk::MessageType::Warning,
            gtk::ButtonsType::None,
            &format!("Discard unsaved changes to {}?", title(path, false)),
        );
        dlg.add_button("Cancel", gtk::ResponseType::Cancel);
        dlg.add_button("Discard", gtk::ResponseType::Accept);
        dlg.set_default_response(gtk::ResponseType::Cancel);
        let ok = dlg.run() == gtk::ResponseType::Accept;
        dlg.close();
        ok
    }
}
