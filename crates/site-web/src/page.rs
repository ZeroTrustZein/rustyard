//! What every page does: the visitor's system, the floating header, dates
//! as "8 days ago" and the download for this computer.

use std::cell::Cell;
use std::rc::Rc;

use js_sys::{Array, Date, Function, Intl, Object, Promise, Reflect};
use wasm_bindgen::JsCast;
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::{JsFuture, spawn_local};
use web_sys::{
    AddEventListenerOptions, Document, Element, HtmlElement, HtmlInputElement, HtmlTimeElement, Navigator, Window,
};

use crate::dom::{data, elements, first, js_round, on};

/// The visitor's system, as Rustyard names it; "" on phones and tablets.
pub fn system(user_agent: &str) -> &'static str {
    let has = |s: &str| user_agent.contains(s);
    if has("Android") || has("iPhone") || has("iPad") {
        ""
    } else if has("Windows") {
        "windows"
    } else if has("Mac") {
        "macos"
    } else {
        "linux"
    }
}

/// Selects the visitor's system in the hero's macOS/Windows/Linux switch.
pub fn pick_system(document: &Document, system: &str) {
    if let Some(input) = document
        .get_element_by_id(&format!("get-{system}"))
        .and_then(|el| el.dyn_into::<HtmlInputElement>().ok())
    {
        input.set_checked(true);
    }
}

/// How far the header has eased into its floating pill: 0 at the top of the
/// page, 1 after 120px of scroll, set at most once a frame.
pub fn lift_header(window: &Window, document: &Document) {
    let Some(header) = first::<HtmlElement>(document.query_selector(".top")) else {
        return;
    };
    let frame = Rc::new(Cell::new(0));
    let lift = {
        let (window, frame) = (window.clone(), frame.clone());
        move || {
            frame.set(0);
            let lift = (window.scroll_y().unwrap_or(0.0) / 120.0).clamp(0.0, 1.0);
            let _ = header.style().set_property("--lift", &format!("{lift:.3}"));
            let _ = header.toggle_attribute_with_force("data-at-top", lift == 0.0);
        }
    };
    lift();
    let next = Closure::<dyn FnMut()>::new(lift);
    let next: Function = next.into_js_value().unchecked_into();
    let on_scroll = {
        let window = window.clone();
        Closure::<dyn FnMut()>::new(move || {
            if frame.get() == 0 {
                frame.set(window.request_animation_frame(&next).unwrap_or(0));
            }
        })
    };
    let options = AddEventListenerOptions::new();
    options.set_passive(true);
    let _ = window.add_event_listener_with_callback_and_add_event_listener_options(
        "scroll",
        on_scroll.as_ref().unchecked_ref(),
        &options,
    );
    on_scroll.forget();
}

/// "Dec 10, 2026" as "8 days ago", in the visitor's own time.
pub fn relative_dates(document: &Document) {
    let times: Vec<HtmlTimeElement> = elements(document.query_selector_all("time[data-rel]"));
    if times.is_empty() {
        return;
    }
    let options = Object::new();
    let _ = Reflect::set(&options, &"numeric".into(), &"auto".into());
    let format = Intl::RelativeTimeFormat::new(&Array::of1(&"en".into()), &options);
    for time in times {
        let days = js_round((Date::parse(&time.date_time()) - Date::now()) / 86_400_000.0);
        if days.is_nan() || days > 0.0 {
            continue;
        }
        time.set_title(&time.text_content().unwrap_or_default());
        let (value, unit) = ago(days);
        time.set_text_content(Some(&String::from(format.format(value, unit))));
    }
}

/// The value and unit to say `days` (zero or less) in.
fn ago(days: f64) -> (f64, &'static str) {
    if days > -30.0 {
        (days, "day")
    } else if days > -365.0 {
        (js_round(days / 30.4), "month")
    } else {
        (js_round(days / 365.0), "year")
    }
}

/// Where a page offers downloads: the one for this computer as the big button,
/// the others in a line under it, and the steps for this system.
pub fn downloads(window: &Window, document: &Document, system: &'static str) {
    let all: Vec<HtmlElement> = elements(document.query_selector_all(".downloads [data-os]"));
    let Some(holder) = first::<Element>(document.query_selector(".downloads")) else {
        return;
    };
    if all.is_empty() {
        return;
    }
    let (navigator, document) = (window.navigator(), document.clone());
    spawn_local(async move {
        // Macs do not say which kind they are, and most sold since 2020 are ARM.
        let usual = if system == "macos" { "arm" } else { "x86" };
        let arch = architecture(&navigator).await.unwrap_or_else(|| usual.to_owned());
        show_download(&document, &holder, &all, system, &arch);
    });
}

async fn architecture(navigator: &Navigator) -> Option<String> {
    let data = Reflect::get(navigator, &"userAgentData".into()).ok()?;
    let ask: Function = Reflect::get(&data, &"getHighEntropyValues".into())
        .ok()?
        .dyn_into()
        .ok()?;
    let answer: Promise = ask
        .call1(&data, &Array::of1(&"architecture".into()))
        .ok()?
        .dyn_into()
        .ok()?;
    let info = JsFuture::from(answer).await.ok()?;
    Reflect::get(&info, &"architecture".into())
        .ok()?
        .as_string()
        .filter(|a| !a.is_empty())
}

fn show_download(document: &Document, holder: &Element, all: &[HtmlElement], system: &str, arch: &str) {
    let os = |a: &HtmlElement| data(a, "os");
    let here: Vec<usize> = (0..all.len())
        .filter(|&i| os(&all[i]).as_deref() == Some(system))
        .collect();
    let mine = here
        .iter()
        .copied()
        .find(|&i| data(&all[i], "arch").as_deref() == Some(arch))
        .or_else(|| here.first().copied());
    let Ok(others) = document.create_element("p") else {
        return;
    };
    others.set_class_name("others");
    let _ = others.append_with_str_1(if mine.is_some() {
        "Other computers: "
    } else {
        "Download for: "
    });
    for (i, a) in all.iter().enumerate() {
        if Some(i) == mine {
            continue;
        }
        a.set_class_name("");
        let text = a.text_content().unwrap_or_default().replacen("Download for ", "", 1);
        a.set_text_content(Some(&text));
        let _ = others.append_with_node_1(a);
        let _ = others.append_with_str_1(" ");
    }
    if let Some(mine) = mine.map(|i| &all[i]) {
        let _ = mine.class_list().add_1("big");
        holder.replace_children_with_node_1(mine);
    } else {
        holder.replace_children_with_node_0();
        if let Some(missing) = document
            .get_element_by_id("unavailable")
            .and_then(|el| el.dyn_into::<HtmlElement>().ok())
        {
            missing.set_hidden(false);
            if system.is_empty() {
                missing.set_text_content(Some("Open this page on your computer to download."));
            }
        }
    }
    if others.query_selector("a").ok().flatten().is_some() {
        let _ = holder.after_with_node_1(&others);
    }
    let steps: Vec<HtmlElement> = elements(document.query_selector_all(".steps [data-os], .portable[data-os]"));
    if steps.iter().any(|s| os(s).as_deref() == Some(system)) {
        for s in &steps {
            s.set_hidden(os(s).as_deref() != Some(system));
        }
    }
}

/// The thank-you note, once a download link that starts a file is pressed.
pub fn thanks(document: &Document) {
    let Some(thanks) = document
        .get_element_by_id("thanks")
        .and_then(|el| el.dyn_into::<HtmlElement>().ok())
    else {
        return;
    };
    let Some(main) = first::<Element>(document.query_selector("main")) else {
        return;
    };
    on(&main, "click", move |e| {
        let link = e
            .target()
            .and_then(|t| t.dyn_into::<Element>().ok())
            .and_then(|t| t.closest(".downloads a, .others a, .portable a").ok().flatten());
        // Without a direct file the link opens a list to choose from instead.
        let href = link.and_then(|l| Reflect::get(&l, &"href".into()).ok()?.as_string());
        if href.is_some_and(|h| h.contains("/releases/download/")) {
            thanks.set_hidden(false);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_the_system_like_the_app() {
        let mac = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36";
        let windows = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36";
        let iphone = "Mozilla/5.0 (iPhone; CPU iPhone OS 17_0 like Mac OS X)";
        let android = "Mozilla/5.0 (Linux; Android 14; Pixel 8)";
        let linux = "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36";
        assert_eq!(system(mac), "macos");
        assert_eq!(system(windows), "windows");
        assert_eq!(system(iphone), "");
        assert_eq!(system(android), "");
        assert_eq!(system(linux), "linux");
    }

    #[test]
    fn says_days_then_months_then_years() {
        assert_eq!(ago(0.0), (0.0, "day"));
        assert_eq!(ago(-29.0), (-29.0, "day"));
        assert_eq!(ago(-30.0), (-1.0, "month"));
        assert_eq!(ago(-364.0), (-12.0, "month"));
        assert_eq!(ago(-365.0), (-1.0, "year"));
        assert_eq!(ago(-912.0), (-2.0, "year"));
    }
}
