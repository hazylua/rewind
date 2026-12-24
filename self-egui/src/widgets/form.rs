use egui::{
    Color32, CursorIcon, Frame, Margin, Rect, Response, RichText, Role, Sense, Stroke, StrokeKind,
    TextEdit, Ui, WidgetInfo, pos2, vec2,
};

use crate::{theme, tokens};

const BOX: f32 = 16.0;
const FIELDSET: f32 = 560.0;

pub fn fieldset(ui: &mut Ui, legend: &str, description: &str, fields: impl FnOnce(&mut Ui)) {
    let is_first = ui.min_rect().height() == 0.0;
    let across = ui.max_rect().x_range();
    let shown = Frame::new().inner_margin(Margin::symmetric(16, 24)).show(ui, |ui| {
        ui.set_max_width(FIELDSET);
        ui.spacing_mut().item_spacing.y = 2.0;
        ui.label(RichText::new(legend).font(theme::semibold(tokens::SIZE_TYPE_BODY)));
        if !description.is_empty() {
            ui.label(small(description, theme::colors(ui).text_muted));
        }
        ui.add_space(6.0);
        ui.spacing_mut().item_spacing.y = 4.0 * tokens::SIZE_SPACE;
        fields(ui);
    });
    if !is_first {
        let line = Stroke::new(1.0, theme::colors(ui).border);
        ui.painter().hline(across, shown.response.rect.top(), line);
    }
}

pub fn field<R>(
    ui: &mut Ui,
    label: &str,
    description: &str,
    error: Option<&str>,
    control: impl FnOnce(&mut Ui) -> R,
) -> R {
    let colors = theme::colors(ui);
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = 4.0;
        ui.label(RichText::new(label).font(theme::medium(tokens::SIZE_TYPE_SMALL)));
        if !description.is_empty() {
            ui.label(small(description, colors.text_muted));
        }
        ui.add_space(4.0);
        let result = control(ui);
        if let Some(error) = error {
            ui.add_space(4.0);
            ui.label(small(if error.is_empty() { " " } else { error }, colors.danger));
        }
        result
    })
    .inner
}

fn small(text: &str, color: Color32) -> RichText {
    RichText::new(text).size(tokens::SIZE_TYPE_SMALL).color(color)
}

pub fn text_input(
    ui: &mut Ui,
    name: &str,
    text: &mut String,
    width: f32,
    invalid: bool,
) -> Response {
    let colors = theme::colors(ui);
    let border = if invalid { colors.danger } else { colors.border_strong };
    let inner = tokens::SIZE_CONTROL_H - 2.0;
    let shown = Frame::new()
        .fill(colors.surface)
        .stroke(Stroke::new(1.0, border))
        .corner_radius(tokens::SIZE_RADIUS_CTL)
        .inner_margin(Margin::symmetric(12, 0))
        .show(ui, |ui| {
            let edit = TextEdit::singleline(text)
                .frame(Frame::NONE)
                .margin(Margin::ZERO)
                .align(egui::Align2::LEFT_CENTER)
                .min_size(vec2(0.0, inner))
                .desired_width(width - 26.0);
            ui.add(edit)
        });
    let response = shown.inner;
    super::reveal(&response);
    let typed = text.clone();
    response.widget_info(|| {
        let mut info = WidgetInfo::text_edit(ui.is_enabled(), &typed, &typed, "");
        info.label = Some(name.to_owned());
        info
    });
    if response.has_focus() {
        let ring = Stroke::new(2.0, colors.accent);
        let around = shown.response.rect.expand(2.0);
        ui.painter().rect_stroke(around, tokens::SIZE_RADIUS_CTL, ring, StrokeKind::Outside);
    }
    response
}

pub fn checkbox(ui: &mut Ui, checked: &mut bool, label: &str) -> Response {
    let colors = theme::colors(ui);
    let font = theme::sans(tokens::SIZE_TYPE_BODY);
    let text = ui.painter().layout_no_wrap(label.to_owned(), font, colors.text);
    let size = vec2(BOX + 8.0 + text.size().x, tokens::SIZE_CONTROL_H);
    let (rect, mut response) = ui.allocate_exact_size(size, Sense::click());
    super::reveal(&response);
    if response.clicked() {
        *checked = !*checked;
        response.mark_changed();
    }
    response.widget_info(|| WidgetInfo::selected(Role::CheckBox, ui.is_enabled(), *checked, label));
    let square =
        Rect::from_min_size(pos2(rect.left(), rect.center().y - BOX / 2.0), vec2(BOX, BOX));
    let (fill, border) = if *checked {
        (colors.accent_fill, colors.accent_fill)
    } else if response.hovered() {
        (colors.surface, colors.text_muted)
    } else {
        (colors.surface, colors.border_strong)
    };
    let painter = ui.painter();
    let radius = tokens::SIZE_RADIUS_CTL;
    painter.rect(square, radius, fill, Stroke::new(1.0, border), StrokeKind::Inside);
    if *checked {
        let at = |x: f32, y: f32| square.min + vec2(x, y);
        let check = vec![at(4.0, 8.5), at(7.0, 11.5), at(12.0, 5.0)];
        painter.line(check, Stroke::new(1.5, colors.accent_contrast));
    }
    if response.has_focus() {
        let ring = Stroke::new(2.0, colors.accent);
        painter.rect_stroke(square.expand(2.0), radius, ring, StrokeKind::Outside);
    }
    painter.galley(
        pos2(square.right() + 8.0, rect.center().y - text.size().y / 2.0),
        text,
        colors.text,
    );
    response.on_hover_cursor(CursorIcon::PointingHand)
}
