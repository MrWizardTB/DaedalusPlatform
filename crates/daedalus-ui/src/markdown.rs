//! Reads the little Markdown that documentation and answers are written in.

use egui::text::{LayoutJob, TextFormat};
use egui::{Frame, Margin, Ui};

use crate::theme;

pub fn show(ui: &mut Ui, text: &str) {
    write(ui, text, false);
}

/// With headings of different sizes, as on a page.
pub fn page(ui: &mut Ui, text: &str) {
    write(ui, text, true);
}

fn write(ui: &mut Ui, text: &str, page: bool) {
    let p = theme::p();
    let mut code: Option<Vec<&str>> = None;
    let mut para = String::new();
    ui.spacing_mut().item_spacing.y = 7.0;
    for l in text.lines() {
        if l.trim_start().starts_with("```") {
            match code.take() {
                Some(c) => block(ui, &c.join("\n")),
                None => {
                    flush(ui, &mut para);
                    code = Some(Vec::new());
                }
            }
        } else if let Some(c) = &mut code {
            c.push(l);
        } else if l.trim().is_empty() {
            flush(ui, &mut para);
        } else if matches!(l.trim(), "---" | "***" | "___") {
            flush(ui, &mut para);
            ui.separator();
        } else if let Some(h) = l.strip_prefix('#') {
            flush(ui, &mut para);
            let size = match h.len() - h.trim_start_matches('#').len() {
                0 if page => 24.0,
                1 if page => 19.0,
                2 if page => 16.0,
                _ => 14.0,
            };
            if page {
                ui.add_space(6.0);
            }
            ui.label(egui::RichText::new(h.trim_start_matches('#').trim()).font(theme::semibold(size)));
        } else {
            let item = l.trim_start().strip_prefix("- ").or(l.trim_start().strip_prefix("* "));
            if let Some(i) = item {
                flush(ui, &mut para);
                para = format!("• {i}");
            } else {
                if !para.is_empty() {
                    para.push(if para.ends_with("  ") { '\n' } else { ' ' });
                }
                para.push_str(l);
            }
        }
    }
    if let Some(c) = code {
        block(ui, &c.join("\n"));
    }
    flush(ui, &mut para);
    ui.visuals_mut().override_text_color = Some(p.text);
}

fn block(ui: &mut Ui, text: &str) {
    let p = theme::p();
    Frame::new()
        .fill(p.editor)
        .corner_radius(5)
        .inner_margin(Margin::symmetric(8, 6))
        .show(ui, |ui| {
            ui.add(
                egui::Label::new(
                    egui::RichText::new(text.trim_end())
                        .font(theme::mono(12.5))
                        .color(p.text),
                )
                .wrap()
                .selectable(true),
            );
        });
}

fn flush(ui: &mut Ui, para: &mut String) {
    if !para.trim().is_empty() {
        ui.add(
            egui::Label::new(inline(para.trim_end(), ui.available_width()))
                .wrap()
                .selectable(true),
        );
    }
    para.clear();
}

/// `code`, **strong** and links become what they mean.
/// The few HTML entities servers put in their documentation ("&lt;display&gt;").
fn entities(s: &str) -> String {
    if !s.contains('&') {
        return s.to_string();
    }
    s.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&nbsp;", "\u{a0}")
        .replace("&amp;", "&")
}

fn inline(text: &str, width: f32) -> LayoutJob {
    let p = theme::p();
    let mut job = LayoutJob::default();
    job.wrap.max_width = width;
    let plain = TextFormat::simple(theme::ui(13.0), p.text);
    let strong = TextFormat::simple(theme::semibold(13.0), p.text);
    let mut code = TextFormat::simple(theme::mono(12.5), p.text);
    code.background = p.hover;
    let link = TextFormat::simple(theme::ui(13.0), p.link);
    let mut slanted = plain.clone();
    slanted.italics = true;
    let mut rest = text;
    while !rest.is_empty() {
        let next = rest.find(['`', '*', '_', '[', '!', '\\']).unwrap_or(rest.len());
        if next > 0 {
            job.append(&entities(&rest[..next]), 0.0, plain.clone());
            rest = &rest[next..];
            continue;
        }
        // "_word_" leans only at the edges of words: snake_case stays as it is.
        if let Some(r) = rest.strip_prefix('_')
            && !job.text.chars().last().is_some_and(char::is_alphanumeric)
            && let Some(end) = r.find('_').filter(|e| *e > 0)
            && !r[end + 1..].chars().next().is_some_and(char::is_alphanumeric)
        {
            job.append(&entities(&r[..end]), 0.0, slanted.clone());
            rest = &r[end + 1..];
            continue;
        }
        // A backslash keeps the next sign as it is: `\(` is `(`.
        if let Some(r) = rest.strip_prefix('\\')
            && let Some(c) = r.chars().next().filter(char::is_ascii_punctuation)
        {
            job.append(&r[..1], 0.0, plain.clone());
            rest = &r[c.len_utf8()..];
            continue;
        }
        // Pictures are left out: a hint has no room for them.
        if let Some(r) = rest.strip_prefix("![")
            && let Some((_, more)) = r.split_once("](")
            && let Some((_, after)) = more.split_once(')')
        {
            rest = after.strip_prefix(' ').unwrap_or(after);
            continue;
        }
        let mut took = false;
        for (mark, f) in [("`", &code), ("**", &strong), ("*", &slanted)] {
            if let Some(r) = rest.strip_prefix(mark)
                && let Some(end) = r.find(mark).filter(|e| *e > 0)
            {
                let words = if mark == "`" {
                    r[..end].to_string()
                } else {
                    entities(&r[..end])
                };
                job.append(&words, 0.0, f.clone());
                rest = &r[end + mark.len()..];
                took = true;
                break;
            }
        }
        if !took
            && let Some(r) = rest.strip_prefix('[')
            && let Some((name, more)) = r.split_once("](")
            && let Some((_, after)) = more.split_once(')')
        {
            job.append(&entities(name), 0.0, link.clone());
            rest = after;
            took = true;
        }
        if !took {
            let n = rest.chars().next().map_or(1, char::len_utf8);
            job.append(&rest[..n], 0.0, plain.clone());
            rest = &rest[n..];
        }
    }
    job
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn marks_are_not_shown() {
        assert_eq!(inline("a `b*c` **d** [e](http://f) * g", 100.0).text, "a b*c d e * g");
        assert_eq!(inline("[open `x", 100.0).text, "[open `x");
        assert_eq!(
            inline("_Widely used_ and snake_case_name", 100.0).text,
            "Widely used and snake_case_name"
        );
        assert_eq!(inline("[ &lt;a&gt; ] &amp; `&lt;`", 100.0).text, "[ <a> ] & &lt;");
        assert_eq!(inline("a \\(b\\) ![icon](x.svg) c! d\\", 100.0).text, "a (b) c! d\\");
    }
}
