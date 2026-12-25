//! How a running or finished operation looks.

use crate::i18n::Language;
use crate::job::{Job, JobState, Work, describe};
use crate::ui::{
    ACCENT, Button, DANGER, EDGE, FACE, SOFT, dialog, dialog_body, fact, footer, icon,
    progress_bar, shadow,
};
use gpui_kit::assets::IconName;
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Div, FontWeight, SharedString, Stateful, div, px};
use sunduk_core::SundukError;

/// "Extracting", "Extracted", "Failed" and so on.
pub fn job_title(job: &Job, lang: Language) -> &'static str {
    match (&job.state, &job.task.work) {
        (JobState::Running, _) if job.is_paused() => lang.tr("Paused"),
        (JobState::Running, Work::Extract(_)) => lang.tr("Extracting"),
        (JobState::Running, Work::Create { .. }) => lang.tr("Creating archive"),
        (JobState::Running, Work::Update { .. }) => lang.tr("Updating archive"),
        (JobState::Running, Work::Test { .. }) => lang.tr("Testing"),
        (JobState::Done(_), Work::Extract(_)) => lang.tr("Extracted"),
        (JobState::Done(_), Work::Create { .. }) => lang.tr("Archive created"),
        (JobState::Done(_), Work::Update { .. }) => lang.tr("Archive updated"),
        (JobState::Done(_), Work::Test { .. }) => lang.tr("Archive is intact"),
        (JobState::Failed(SundukError::Cancelled), _) => lang.tr("Cancelled"),
        (JobState::Failed(SundukError::AlreadyExists(_)), _) => lang.tr("Files already exist"),
        (JobState::Failed(_), _) => lang.tr("Failed"),
    }
}

pub fn archive_name(job: &Job) -> String {
    job.task.archive().file_name().unwrap_or_default().to_string_lossy().into_owned()
}

/// One line about the result.
fn job_result(job: &Job, lang: Language) -> String {
    match &job.state {
        JobState::Running => String::new(),
        // Nothing was added, only taken out.
        JobState::Done(report) if report.files == 0 => {
            format!("{}, {}", archive_name(job), lang.duration(report.elapsed_ms))
        }
        JobState::Done(report) => format!(
            "{}, {}, {}",
            lang.files(report.files),
            lang.bytes(report.bytes),
            lang.duration(report.elapsed_ms)
        ),
        JobState::Failed(SundukError::Cancelled) => archive_name(job),
        JobState::Failed(error) => describe(error, lang),
    }
}

fn percent(job: &Job) -> Option<f32> {
    match job.state {
        JobState::Done(_) => Some(100.0),
        // The last files may still be on their way to the disk when everything is read.
        _ => job.progress().map(|progress| progress.percent.min(99.0) as f32),
    }
}

/// The bar with the percent and the name of the current file above it.
fn job_progress(job: &Job, lang: Language) -> Div {
    let file: SharedString = match job.progress() {
        Some(progress) if !progress.current_file.is_empty() => progress.current_file.into(),
        _ => lang.tr("Preparing...").into(),
    };
    let percent = percent(job);
    div()
        .flex()
        .flex_col()
        .gap(px(5.0))
        .child(
            div()
                .flex()
                .gap(px(12.0))
                .child(div().flex_1().min_w_0().truncate().child(file))
                .child(div().flex_none().child(format!("{:.0}%", percent.unwrap_or(0.0)))),
        )
        .child(progress_bar(percent))
}

/// The numbers under the bar.
fn job_numbers(job: &Job, lang: Language) -> Div {
    let dash = || "—".to_owned();
    let (elapsed, left, done, speed) = match job.progress() {
        Some(p) => (
            lang.duration(p.elapsed_ms),
            p.eta_ms.map_or_else(dash, |ms| lang.duration(ms.max(1000))),
            lang.bytes(p.bytes_done),
            lang.speed(p.speed_mb_s),
        ),
        None => (dash(), dash(), dash(), dash()),
    };
    div()
        .flex()
        .flex_col()
        .gap(px(3.0))
        .child(fact(lang.tr("Elapsed time"), elapsed))
        .child(fact(lang.tr("Time left"), left))
        .child(fact(lang.tr("Processed"), done))
        .child(fact(lang.tr("Speed"), speed))
}

pub fn job_dialog(
    job: &Job,
    lang: Language,
    buttons: Vec<Button>,
    close: AnyElement,
) -> Stateful<Div> {
    let percent = percent(job).unwrap_or(0.0);
    let title = format!("{:.0}% — {}", percent, job_title(job, lang));
    let destination = job.task.destination().map(|path| path.to_string_lossy().into_owned());
    dialog(title, px(440.0), close)
        .child(
            dialog_body()
                .child(
                    div()
                        .flex_none()
                        .truncate()
                        .child(lang.trf("Archive {}", &[&archive_name(job)])),
                )
                .child(job_progress(job, lang))
                .child(job_numbers(job, lang))
                .children(destination.map(|path| div().flex_none().truncate().text_color(SOFT).child(path))),
        )
        .child(footer().children(buttons))
}

fn state_icon(job: &Job) -> gpui_kit::Svg {
    match &job.state {
        JobState::Failed(_) => icon(IconName::CircleAlert).text_color(DANGER),
        _ => icon(IconName::CircleCheck).text_color(gpui_kit::hsla(0.36, 0.72, 0.36, 1.0)),
    }
}

/// The result as a message with buttons, for the small windows.
pub fn job_message(
    job: &Job,
    lang: Language,
    buttons: Vec<Button>,
    close: AnyElement,
) -> Stateful<Div> {
    dialog(archive_name(job), px(440.0), close)
        .child(
            dialog_body().child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(12.0))
                    .py(px(6.0))
                    .child(state_icon(job).size(px(30.0)))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w_0()
                            .gap(px(4.0))
                            .child(
                                div().font_weight(FontWeight::SEMIBOLD).child(job_title(job, lang)),
                            )
                            .child(div().text_color(SOFT).child(job_result(job, lang))),
                    ),
            ),
        )
        .child(footer().children(buttons))
}

/// The card in the corner of the main window.
pub fn job_card(job: &Job, lang: Language, buttons: Vec<Button>, close: Option<AnyElement>) -> Div {
    div()
        .occlude()
        .flex()
        .flex_col()
        .gap(px(8.0))
        .w(px(340.0))
        .p(px(12.0))
        .rounded(px(4.0))
        .bg(FACE)
        .border_1()
        .border_color(if job.is_running() { ACCENT } else { EDGE })
        .shadow(shadow())
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(8.0))
                .when(!job.is_running(), |this| this.child(state_icon(job).size(px(18.0))))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(job_title(job, lang)),
                )
                .children(close),
        )
        .child(if job.is_running() {
            job_progress(job, lang)
        } else {
            div().text_color(SOFT).child(job_result(job, lang))
        })
        .when(!buttons.is_empty(), |this| {
            this.child(div().flex().justify_end().gap(px(8.0)).children(buttons))
        })
}
