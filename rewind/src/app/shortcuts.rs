use eframe::egui::Ui;
use self_egui::widgets::{Shortcut, shortcuts};

use crate::messages::message;

pub fn show_for_buffer(ui: &mut Ui) {
    show(ui, message!("keys.oldestAndLive"), true);
}

pub fn show_for_clip(ui: &mut Ui) {
    show(ui, message!("keys.startAndEnd"), false);
}

fn show(ui: &mut Ui, ends: &str, can_mark: bool) {
    let shift = message!("keys.shift");
    let all = [
        (&[message!("keys.space")][..], message!("keys.playOrPause")),
        (&["J", "K", "L"], message!("keys.backPauseForward")),
        (&[",", "."], message!("keys.frame")),
        (&[shift, "\u{2190}", "\u{2192}"], message!("keys.second")),
        (&["\u{2190}", "\u{2192}"], message!("keys.scroll")),
        (&["\u{2212}", "+"], message!("keys.zoom")),
        (&[message!("keys.home"), message!("keys.end")], ends),
        (&["I", "O"], message!("keys.mark")),
    ];
    let shown = if can_mark { &all[..] } else { &all[..all.len() - 1] };
    let shown: Vec<_> = shown.iter().map(|(keys, name)| Shortcut { keys, name }).collect();
    shortcuts(ui, &shown);
}
