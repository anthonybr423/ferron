//! PDF options, silent printing and find in page with a match count, on top of
//! the WebView2 interfaces that `wry` does not wrap.

use wry::WebView;

/// Largest paper side or margin, in inches.
const MAX_INCHES: f64 = 200.0;

/// Margins in inches.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Margins {
    pub top: f64,
    pub bottom: f64,
    pub left: f64,
    pub right: f64,
}

/// Page layout. `None` keeps the WebView2 default (Letter, 0.4 inch margins).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PdfOptions {
    pub landscape: bool,
    /// From 0.1 to 2.
    pub scale: Option<f64>,
    /// Width and height of the paper in inches.
    pub page_size: Option<(f64, f64)>,
    pub margins: Option<Margins>,
    pub print_background: bool,
    pub header_footer: bool,
    pub header_title: Option<String>,
    pub footer_url: Option<String>,
}

/// Options of a print without the dialog.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PrintOptions {
    pub layout: PdfOptions,
    /// Printer name; `None` uses the default printer.
    pub printer: Option<String>,
    pub copies: Option<u32>,
    /// For example `1-3,5`.
    pub page_ranges: Option<String>,
}

/// State of a find session.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FindResult {
    pub matches: u32,
    /// Position of the selected match, from 1; 0 when none is selected.
    pub active: u32,
}

impl PdfOptions {
    pub(crate) fn validate(&self) -> Result<(), String> {
        if self.scale.is_some_and(|s| !(0.1..=2.0).contains(&s)) {
            return Err("`scale` must be from 0.1 to 2".into());
        }
        let side = |n: f64| n > 0.0 && n <= MAX_INCHES;
        if self.page_size.is_some_and(|(w, h)| !side(w) || !side(h)) {
            return Err("the paper size is out of range".into());
        }
        let margin = |n: f64| (0.0..=MAX_INCHES).contains(&n);
        if self
            .margins
            .is_some_and(|m| ![m.top, m.bottom, m.left, m.right].into_iter().all(margin))
        {
            return Err("the margins are out of range".into());
        }
        let texts = [&self.header_title, &self.footer_url];
        if texts.into_iter().flatten().any(|text| text.contains('\0')) {
            return Err("texts must not contain NUL".into());
        }
        Ok(())
    }
}

impl PrintOptions {
    pub(crate) fn validate(&self) -> Result<(), String> {
        if self.copies.is_some_and(|n| !(1..=999).contains(&n)) {
            return Err("`copies` must be from 1 to 999".into());
        }
        let texts = [&self.printer, &self.page_ranges];
        if texts.into_iter().flatten().any(|text| text.contains('\0')) {
            return Err("texts must not contain NUL".into());
        }
        self.layout.validate()
    }
}

pub(crate) type Reply<T> = Box<dyn FnOnce(Result<T, String>) + Send>;

#[cfg(windows)]
pub(crate) use win::{find, find_step, print_silent, print_to_pdf, stop_find};

#[cfg(not(windows))]
mod other {
    use std::path::Path;

    use super::*;

    const UNSUPPORTED: &str = "only supported on Windows";

    pub(crate) fn print_to_pdf(_: &WebView, _: &Path, _: &PdfOptions, reply: Reply<()>) {
        reply(Err(UNSUPPORTED.into()));
    }

    pub(crate) fn print_silent(_: &WebView, _: &PrintOptions, reply: Reply<()>) {
        reply(Err(UNSUPPORTED.into()));
    }

    pub(crate) fn find(_: &WebView, _: &str, _: bool, reply: Reply<FindResult>) {
        reply(Err(UNSUPPORTED.into()));
    }

    pub(crate) fn find_step(_: &WebView, _: bool, reply: Reply<FindResult>) {
        reply(Err(UNSUPPORTED.into()));
    }

    pub(crate) fn stop_find(_: &WebView) {
        eprintln!("Find in page is {UNSUPPORTED}");
    }
}

#[cfg(not(windows))]
pub(crate) use other::{find, find_step, print_silent, print_to_pdf, stop_find};

#[cfg(windows)]
mod win {
    use std::{cell::RefCell, path::Path, rc::Rc};

    use webview2_com::{
        FindActiveMatchIndexChangedEventHandler, FindStartCompletedHandler,
        Microsoft::Web::WebView2::Win32::*, PrintCompletedHandler, PrintToPdfCompletedHandler,
    };
    use windows_core::{HSTRING, Interface};
    use wry::WebViewExtWindows;

    use super::*;

    /// Shared so that a call that fails to start can still answer.
    type Once<T> = Rc<RefCell<Option<Reply<T>>>>;

    fn once<T>(reply: Reply<T>) -> Once<T> {
        Rc::new(RefCell::new(Some(reply)))
    }

    fn answer<T>(reply: &Once<T>, result: Result<T, String>) {
        let reply = reply.borrow_mut().take();
        if let Some(reply) = reply {
            reply(result);
        }
    }

    fn settings(
        webview: &WebView,
        options: &PdfOptions,
    ) -> windows_core::Result<ICoreWebView2PrintSettings> {
        let environment = webview.environment().cast::<ICoreWebView2Environment6>()?;
        // SAFETY: setters on a live COM object; the strings outlive each call.
        unsafe {
            let settings = environment.CreatePrintSettings()?;
            settings.SetOrientation(if options.landscape {
                COREWEBVIEW2_PRINT_ORIENTATION_LANDSCAPE
            } else {
                COREWEBVIEW2_PRINT_ORIENTATION_PORTRAIT
            })?;
            if let Some(scale) = options.scale {
                settings.SetScaleFactor(scale)?;
            }
            if let Some((width, height)) = options.page_size {
                settings.SetPageWidth(width)?;
                settings.SetPageHeight(height)?;
            }
            if let Some(margins) = options.margins {
                settings.SetMarginTop(margins.top)?;
                settings.SetMarginBottom(margins.bottom)?;
                settings.SetMarginLeft(margins.left)?;
                settings.SetMarginRight(margins.right)?;
            }
            settings.SetShouldPrintBackgrounds(options.print_background)?;
            settings.SetShouldPrintHeaderAndFooter(options.header_footer)?;
            if let Some(title) = &options.header_title {
                settings.SetHeaderTitle(&HSTRING::from(title))?;
            }
            if let Some(url) = &options.footer_url {
                settings.SetFooterUri(&HSTRING::from(url))?;
            }
            Ok(settings)
        }
    }

    pub(crate) fn print_to_pdf(
        webview: &WebView,
        path: &Path,
        options: &PdfOptions,
        reply: Reply<()>,
    ) {
        let reply = once(reply);
        let done = reply.clone();
        let handler = PrintToPdfCompletedHandler::create(Box::new(move |result, ok| {
            answer(
                &done,
                match result {
                    Ok(()) if ok => Ok(()),
                    Ok(()) => Err("the PDF could not be written".into()),
                    Err(error) => Err(error.to_string()),
                },
            );
            Ok(())
        }));
        let started = settings(webview, options).and_then(|settings| {
            let view = webview.webview().cast::<ICoreWebView2_7>()?;
            // SAFETY: the string, settings and handler outlive the call.
            unsafe { view.PrintToPdf(&HSTRING::from(path), &settings, &handler) }
        });
        if let Err(error) = started {
            answer(&reply, Err(error.to_string()));
        }
    }

    pub(crate) fn print_silent(webview: &WebView, options: &PrintOptions, reply: Reply<()>) {
        let reply = once(reply);
        let done = reply.clone();
        let handler = PrintCompletedHandler::create(Box::new(move |result, status| {
            answer(
                &done,
                match result {
                    Err(error) => Err(error.to_string()),
                    Ok(()) if status == COREWEBVIEW2_PRINT_STATUS_SUCCEEDED => Ok(()),
                    Ok(()) if status == COREWEBVIEW2_PRINT_STATUS_PRINTER_UNAVAILABLE => {
                        Err("the printer is unavailable".into())
                    }
                    Ok(()) => Err("the page could not be printed".into()),
                },
            );
            Ok(())
        }));
        let started = settings(webview, &options.layout).and_then(|settings| {
            let extra = settings.cast::<ICoreWebView2PrintSettings2>()?;
            let view = webview.webview().cast::<ICoreWebView2_16>()?;
            // SAFETY: the strings, settings and handler outlive the calls.
            unsafe {
                if let Some(printer) = &options.printer {
                    extra.SetPrinterName(&HSTRING::from(printer))?;
                }
                if let Some(copies) = options.copies {
                    extra.SetCopies(copies as i32)?;
                }
                if let Some(ranges) = &options.page_ranges {
                    extra.SetPageRanges(&HSTRING::from(ranges))?;
                }
                view.Print(&settings, &handler)
            }
        });
        if let Err(error) = started {
            answer(&reply, Err(error.to_string()));
        }
    }

    fn finder(webview: &WebView) -> windows_core::Result<ICoreWebView2Find> {
        let view = webview.webview().cast::<ICoreWebView2_28>()?;
        // SAFETY: a getter on a live COM object.
        unsafe { view.Find() }
    }

    fn state(find: &ICoreWebView2Find) -> windows_core::Result<FindResult> {
        let (mut matches, mut active) = (0, 0);
        // SAFETY: both pointers are valid outputs.
        unsafe {
            find.MatchCount(&mut matches)?;
            find.ActiveMatchIndex(&mut active)?;
        }
        Ok(FindResult {
            matches: u32::try_from(matches).unwrap_or(0),
            active: u32::try_from(active).unwrap_or(0),
        })
    }

    pub(crate) fn find(webview: &WebView, text: &str, match_case: bool, reply: Reply<FindResult>) {
        let reply = once(reply);
        let started = finder(webview).and_then(|find| {
            let environment = webview.environment().cast::<ICoreWebView2Environment15>()?;
            let done = reply.clone();
            let session = find.clone();
            let handler = FindStartCompletedHandler::create(Box::new(move |result| {
                answer(
                    &done,
                    result
                        .and_then(|()| state(&session))
                        .map_err(|error| error.to_string()),
                );
                Ok(())
            }));
            // SAFETY: the string, options and handler outlive the calls.
            unsafe {
                let options = environment.CreateFindOptions()?;
                options.SetFindTerm(&HSTRING::from(text))?;
                options.SetIsCaseSensitive(match_case)?;
                options.SetShouldHighlightAllMatches(true)?;
                options.SetSuppressDefaultFindDialog(true)?;
                find.Stop()?;
                find.Start(&options, &handler)
            }
        });
        if let Err(error) = started {
            answer(&reply, Err(error.to_string()));
        }
    }

    pub(crate) fn find_step(webview: &WebView, forward: bool, reply: Reply<FindResult>) {
        let reply = once(reply);
        let started = finder(webview).and_then(|find| {
            let step = |find: &ICoreWebView2Find| {
                // SAFETY: methods without arguments on a live COM object.
                unsafe {
                    if forward {
                        find.FindNext()
                    } else {
                        find.FindPrevious()
                    }
                }
            };
            let current = state(&find)?;
            // With fewer than two matches the selection never changes, so no
            // event would follow.
            if current.matches < 2 {
                step(&find)?;
                answer(&reply, Ok(current));
                return Ok(());
            }
            let token = Rc::new(std::cell::Cell::new(0i64));
            let (done, registered) = (reply.clone(), token.clone());
            let session = find.clone();
            let handler = FindActiveMatchIndexChangedEventHandler::create(Box::new(move |_, _| {
                // SAFETY: the token came from the registration below.
                unsafe { session.remove_ActiveMatchIndexChanged(registered.get())? };
                answer(&done, state(&session).map_err(|error| error.to_string()));
                Ok(())
            }));
            let mut added = 0i64;
            // SAFETY: `added` is a valid output and the handler is reference counted.
            unsafe { find.add_ActiveMatchIndexChanged(&handler, &mut added)? };
            token.set(added);
            step(&find)
        });
        if let Err(error) = started {
            answer(&reply, Err(error.to_string()));
        }
    }

    pub(crate) fn stop_find(webview: &WebView) {
        // SAFETY: a method without arguments on a live COM object.
        if let Err(error) = finder(webview).and_then(|find| unsafe { find.Stop() }) {
            eprintln!("Could not stop the search: {error}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn print_options_are_validated() {
        assert!(PrintOptions::default().validate().is_ok());
        let margins = Margins {
            top: 0.0,
            bottom: 0.0,
            left: -1.0,
            right: 0.0,
        };
        for bad in [
            PdfOptions {
                scale: Some(3.0),
                ..Default::default()
            },
            PdfOptions {
                scale: Some(f64::NAN),
                ..Default::default()
            },
            PdfOptions {
                page_size: Some((0.0, 11.0)),
                ..Default::default()
            },
            PdfOptions {
                margins: Some(margins),
                ..Default::default()
            },
            PdfOptions {
                header_title: Some("a\0".into()),
                ..Default::default()
            },
        ] {
            assert!(bad.validate().is_err(), "{bad:?}");
        }
        let copies = PrintOptions {
            copies: Some(0),
            ..Default::default()
        };
        assert!(copies.validate().is_err());
    }
}
