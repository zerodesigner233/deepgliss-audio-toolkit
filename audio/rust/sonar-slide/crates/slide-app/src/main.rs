#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use eframe::egui::{self, Modifiers};
use serde::{Deserialize, Serialize};
use slide_core::{
    curve_value, generate_pitch_bend_points, validate_slide, CurveType, MidiNote, SlideConfig,
    SlideNote,
};
use slide_midi::{
    export_smf_with_options, import_smf, validate_export_with_options, ExportMode, ExportOptions,
    MidiProject,
};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

const MAX_HISTORY: usize = 80;
const CHANNEL_COLORS: [(u8, u8, u8); 8] = [
    (70, 130, 200),
    (90, 170, 140),
    (200, 150, 80),
    (170, 110, 190),
    (80, 170, 190),
    (200, 110, 130),
    (130, 170, 90),
    (150, 130, 200),
];

fn main() -> eframe::Result<()> {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1280.0, 760.0])
            .with_min_inner_size([900.0, 560.0]),
        ..Default::default()
    };
    eframe::run_native(
        "Sonar Slide Note Helper",
        options,
        Box::new(|cc| {
            setup_fonts(&cc.egui_ctx);
            Ok(Box::new(SlideApp::default()))
        }),
    )
}

fn setup_fonts(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    let candidates = [
        r"C:\Windows\Fonts\msyh.ttc",
        r"C:\Windows\Fonts\msyhbd.ttc",
        r"C:\Windows\Fonts\Deng.ttf",
        r"C:\Windows\Fonts\simhei.ttf",
        r"C:\Windows\Fonts\simsun.ttc",
    ];
    for path in candidates {
        if let Ok(data) = std::fs::read(path) {
            fonts
                .font_data
                .insert("cjk".to_owned(), egui::FontData::from_owned(data));
            fonts
                .families
                .entry(egui::FontFamily::Proportional)
                .or_default()
                .insert(0, "cjk".to_owned());
            fonts
                .families
                .entry(egui::FontFamily::Monospace)
                .or_default()
                .push("cjk".to_owned());
            ctx.set_fonts(fonts);
            return;
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Preset {
    bend_range_semitones: f32,
    step_ticks: u64,
    send_rpn: bool,
    default_curve: String,
    default_duration: u64,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct PresetFile {
    #[serde(default)]
    presets: BTreeMap<String, Preset>,
}

#[derive(Clone)]
struct AppSnapshot {
    project: Option<Arc<MidiProject>>,
    slides: Vec<SlideNote>,
    selected_note_id: Option<u64>,
    selected_notes: BTreeSet<u64>,
    selection_anchor: Option<u64>,
    config: SlideConfig,
    default_curve: CurveType,
    default_duration: u64,
    draft_target_pitch: i16,
    draft_duration_ticks: u64,
    draft_curve: CurveType,
}

struct SlideApp {
    project: Option<Arc<MidiProject>>,
    slides: Vec<SlideNote>,
    selected_note_id: Option<u64>,
    selected_notes: BTreeSet<u64>,
    selection_anchor: Option<u64>,
    config: SlideConfig,
    default_curve: CurveType,
    default_duration: u64,
    status: String,
    warnings: Vec<String>,          // blocking errors
    nonfatal_warnings: Vec<String>, // confirmable warnings
    conflict_note_ids: BTreeSet<u64>,
    import_path: Option<PathBuf>,
    // undo / redo
    undo_stack: Vec<AppSnapshot>,
    redo_stack: Vec<AppSnapshot>,
    config_baseline: SlideConfig,
    // presets
    presets: BTreeMap<String, Preset>,
    preset_selected: Option<String>,
    preset_new_name: String,
    preset_message: String,
    // view state
    pitch_center: i32,
    pixels_per_tick: f32,
    pixels_per_semitone: f32,
    channel_filter: Option<u8>,
    track_filter: Option<usize>,
    batch_channel: u8,
    // export/options
    export_mode: ExportMode,
    pending_export_path: Option<PathBuf>,
    pending_export_warnings: Vec<String>,
    // edit draft
    draft_target_pitch: i16,
    draft_duration_ticks: u64,
    draft_curve: CurveType,
}

impl Default for SlideApp {
    fn default() -> Self {
        let (presets, preset_message) = load_presets();
        let preset_selected = presets.keys().next().cloned();
        let mut app = Self {
            project: None,
            slides: Vec::new(),
            selected_note_id: None,
            selected_notes: BTreeSet::new(),
            selection_anchor: None,
            config: SlideConfig::default(),
            default_curve: CurveType::EaseInOut,
            default_duration: 240,
            status: "就绪".into(),
            warnings: Vec::new(),
            nonfatal_warnings: Vec::new(),
            conflict_note_ids: BTreeSet::new(),
            import_path: None,
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
            config_baseline: SlideConfig::default(),
            presets,
            preset_selected,
            preset_new_name: String::new(),
            preset_message,
            pitch_center: 60,
            pixels_per_tick: 0.18,
            pixels_per_semitone: 14.0,
            channel_filter: None,
            track_filter: None,
            batch_channel: 0,
            export_mode: ExportMode::SeparateSlideTrack,
            pending_export_path: None,
            pending_export_warnings: Vec::new(),
            draft_target_pitch: 62,
            draft_duration_ticks: 240,
            draft_curve: CurveType::EaseInOut,
        };
        app.ensure_view_defaults();
        app
    }
}

impl SlideApp {
    fn ensure_view_defaults(&mut self) {
        if self.pixels_per_tick <= 0.0 {
            self.pixels_per_tick = 0.18;
        }
        if self.pixels_per_semitone <= 0.0 {
            self.pixels_per_semitone = 14.0;
        }
        if self.pitch_center == 0 {
            self.pitch_center = 60;
        }
    }

    fn snapshot(&self) -> AppSnapshot {
        AppSnapshot {
            project: self.project.clone(),
            slides: self.slides.clone(),
            selected_note_id: self.selected_note_id,
            selected_notes: self.selected_notes.clone(),
            selection_anchor: self.selection_anchor,
            config: self.config.clone(),
            default_curve: self.default_curve,
            default_duration: self.default_duration,
            draft_target_pitch: self.draft_target_pitch,
            draft_duration_ticks: self.draft_duration_ticks,
            draft_curve: self.draft_curve,
        }
    }

    fn push_undo(&mut self) {
        self.undo_stack.push(self.snapshot());
        if self.undo_stack.len() > MAX_HISTORY {
            self.undo_stack.remove(0);
        }
        self.redo_stack.clear();
    }

    fn restore_snapshot(&mut self, snap: AppSnapshot) {
        self.project = snap.project;
        self.slides = snap.slides;
        self.selected_note_id = snap.selected_note_id;
        self.selected_notes = snap.selected_notes;
        self.selection_anchor = snap.selection_anchor;
        self.config = snap.config;
        self.default_curve = snap.default_curve;
        self.default_duration = snap.default_duration;
        self.draft_target_pitch = snap.draft_target_pitch;
        self.draft_duration_ticks = snap.draft_duration_ticks;
        self.draft_curve = snap.draft_curve;
        self.config_baseline = self.config.clone();
        self.refresh_warnings();
    }

    fn undo(&mut self) {
        if let Some(snap) = self.undo_stack.pop() {
            self.redo_stack.push(self.snapshot());
            self.restore_snapshot(snap);
            self.status = format!("已撤销（可重做 {} 步）", self.redo_stack.len());
        } else {
            self.status = "没有可撤销的操作。".into();
        }
    }

    fn redo(&mut self) {
        if let Some(snap) = self.redo_stack.pop() {
            self.undo_stack.push(self.snapshot());
            self.restore_snapshot(snap);
            self.status = format!("已重做（可撤销 {} 步）", self.undo_stack.len());
        } else {
            self.status = "没有可重做的操作。".into();
        }
    }

    fn handle_shortcuts(&mut self, ctx: &egui::Context) {
        // Avoid stealing keystrokes while typing in text fields.
        if ctx.wants_keyboard_input() {
            return;
        }
        ctx.input_mut(|input| {
            if input.consume_key(Modifiers::COMMAND | Modifiers::SHIFT, egui::Key::Z) {
                self.redo();
                return;
            }
            if input.consume_key(Modifiers::COMMAND, egui::Key::Y) {
                self.redo();
                return;
            }
            if input.consume_key(Modifiers::COMMAND, egui::Key::Z) {
                self.undo();
                return;
            }
            if input.consume_key(Modifiers::COMMAND, egui::Key::O) {
                self.import_midi();
                return;
            }
            if input.consume_key(Modifiers::COMMAND, egui::Key::S) {
                self.export_midi();
                return;
            }
            if input.consume_key(Modifiers::COMMAND, egui::Key::A) {
                self.select_all_visible();
                return;
            }
            if input.consume_key(Modifiers::NONE, egui::Key::Delete) {
                self.delete_slide();
            }
        });
    }

    fn selected_note(&self) -> Option<&MidiNote> {
        let id = self.selected_note_id?;
        self.project.as_ref()?.notes.iter().find(|n| n.id == id)
    }

    fn selected_slide_index(&self) -> Option<usize> {
        let id = self.selected_note_id?;
        self.slides.iter().position(|s| s.source_note_id == id)
    }

    fn visible_note_ids(&self) -> Vec<u64> {
        let Some(project) = &self.project else {
            return Vec::new();
        };
        project
            .notes
            .iter()
            .filter(|n| self.channel_filter.is_none_or(|c| c == n.channel))
            .filter(|n| self.track_filter.is_none_or(|t| t == n.track_index))
            .map(|n| n.id)
            .collect()
    }

    fn present_tracks(&self) -> Vec<usize> {
        let mut set = BTreeSet::new();
        if let Some(project) = &self.project {
            for n in &project.notes {
                set.insert(n.track_index);
            }
        }
        set.into_iter().collect()
    }

    fn track_label(&self, track_index: usize) -> String {
        if let Some(project) = &self.project {
            if let Some(name) = project.track_names.get(track_index) {
                if !name.trim().is_empty() {
                    return format!("T{} {}", track_index + 1, name);
                }
            }
        }
        format!("Track {}", track_index + 1)
    }

    fn present_channels(&self) -> Vec<u8> {
        let mut set = BTreeSet::new();
        if let Some(project) = &self.project {
            for n in &project.notes {
                set.insert(n.channel);
            }
        }
        set.into_iter().collect()
    }

    fn select_single(&mut self, id: u64) {
        self.selected_notes.clear();
        self.selected_notes.insert(id);
        self.selected_note_id = Some(id);
        self.selection_anchor = Some(id);
    }

    fn select_note_with_modifiers(&mut self, id: u64, modifiers: Modifiers) {
        let multi = modifiers.ctrl || modifiers.command || modifiers.mac_cmd;
        if modifiers.shift {
            let anchor = self
                .selection_anchor
                .or(self.selected_note_id)
                .unwrap_or(id);
            let ids = self.visible_note_ids();
            let a = ids.iter().position(|&x| x == anchor);
            let b = ids.iter().position(|&x| x == id);
            match (a, b) {
                (Some(a), Some(b)) => {
                    self.selected_notes.clear();
                    for &x in &ids[a.min(b)..=a.max(b)] {
                        self.selected_notes.insert(x);
                    }
                    self.selected_note_id = Some(id);
                }
                _ => self.select_single(id),
            }
        } else if multi {
            if self.selected_notes.remove(&id) {
                self.selected_note_id = self.selected_notes.iter().next().copied();
                self.selection_anchor = self.selected_note_id;
            } else {
                self.selected_notes.insert(id);
                self.selected_note_id = Some(id);
                self.selection_anchor = Some(id);
            }
        } else {
            self.select_single(id);
        }
    }

    fn select_all_visible(&mut self) {
        let ids = self.visible_note_ids();
        if ids.is_empty() {
            self.status = "当前筛选下没有可选音符。".into();
            return;
        }
        self.selected_notes = ids.into_iter().collect();
        self.selected_note_id = self.selected_notes.iter().next().copied();
        self.selection_anchor = self.selected_note_id;
        self.status = format!("已选择 {} 个音符。", self.selected_notes.len());
    }

    fn clear_selection(&mut self) {
        self.selected_notes.clear();
        self.selected_note_id = None;
        self.selection_anchor = None;
        self.status = "已清空选择。".into();
    }

    fn select_channel(&mut self, channel: u8) {
        let Some(project) = &self.project else {
            return;
        };
        let ids: BTreeSet<u64> = project
            .notes
            .iter()
            .filter(|n| n.channel == channel)
            .map(|n| n.id)
            .collect();
        if ids.is_empty() {
            self.status = format!("通道 {} 没有音符。", channel + 1);
            return;
        }
        self.selected_notes = ids;
        self.selected_note_id = self.selected_notes.iter().next().copied();
        self.selection_anchor = self.selected_note_id;
        self.status = format!(
            "已选择通道 {} 的 {} 个音符。",
            channel + 1,
            self.selected_notes.len()
        );
        self.sync_draft_from_selection();
    }

    fn sync_draft_from_selection(&mut self) {
        if let Some(idx) = self.selected_slide_index() {
            let s = &self.slides[idx];
            self.draft_target_pitch = s.target_pitch as i16;
            self.draft_duration_ticks = s.duration_ticks;
            self.draft_curve = s.curve_type;
        } else if let Some(n) = self.selected_note().cloned() {
            self.draft_target_pitch = (n.pitch as i16 + 2).min(127);
            self.draft_duration_ticks = self.default_duration.max(1);
            self.draft_curve = self.default_curve;
        }
    }

    fn upsert_slide(&mut self, note_id: u64, target: u8, dur: u64, curve: CurveType) -> bool {
        let dur = dur.max(1);
        if let Some(slide) = self.slides.iter_mut().find(|s| s.source_note_id == note_id) {
            let changed = slide.target_pitch != target
                || slide.duration_ticks != dur
                || slide.curve_type != curve;
            slide.target_pitch = target;
            slide.duration_ticks = dur;
            slide.curve_type = curve;
            changed
        } else {
            self.slides.push(SlideNote {
                source_note_id: note_id,
                target_pitch: target,
                duration_ticks: dur,
                curve_type: curve,
            });
            true
        }
    }

    fn create_or_update_slide(&mut self) {
        let Some(note_id) = self.selected_note_id else {
            self.status = "请先选择一个音符。".into();
            return;
        };
        let target = self.draft_target_pitch.clamp(0, 127) as u8;
        let dur = self.draft_duration_ticks.max(1);
        let changed = self
            .slides
            .iter()
            .find(|s| s.source_note_id == note_id)
            .is_none_or(|s| {
                s.target_pitch != target
                    || s.duration_ticks != dur
                    || s.curve_type != self.draft_curve
            });
        if changed {
            self.push_undo();
        }
        self.upsert_slide(note_id, target, dur, self.draft_curve);
        self.status = format!("已创建/更新 Slide（note #{note_id}）");
        self.selected_notes.insert(note_id);
        self.refresh_warnings();
    }

    fn apply_slide_to_selected(&mut self) {
        let ids: Vec<u64> = self.selected_notes.iter().copied().collect();
        if ids.is_empty() {
            self.status = "请先选择音符（可 Ctrl/Shift 多选）。".into();
            return;
        }
        let delta = match self.selected_note() {
            Some(n) => self.draft_target_pitch - n.pitch as i16,
            None => 0,
        };
        let Some(project) = &self.project else {
            return;
        };
        let targets: Vec<(u64, u8)> = ids
            .iter()
            .filter_map(|id| {
                project
                    .notes
                    .iter()
                    .find(|n| n.id == *id)
                    .map(|n| (*id, (n.pitch as i16 + delta).clamp(0, 127) as u8))
            })
            .collect();
        if targets.is_empty() {
            self.status = "所选音符已不存在。".into();
            return;
        }
        self.push_undo();
        for (id, target) in targets {
            self.upsert_slide(id, target, self.draft_duration_ticks, self.draft_curve);
        }
        self.status = format!(
            "已批量应用 Slide 到 {} 个音符（相对偏移 {:+} st，时长 {} ticks，曲线 {}）",
            ids.len(),
            delta,
            self.draft_duration_ticks.max(1),
            self.draft_curve.label()
        );
        self.refresh_warnings();
    }

    fn delete_slide(&mut self) {
        let ids: Vec<u64> = if self.selected_notes.len() > 1 {
            self.selected_notes.iter().copied().collect()
        } else {
            self.selected_note_id.into_iter().collect()
        };
        if ids.is_empty() {
            return;
        }
        let count = self
            .slides
            .iter()
            .filter(|s| ids.contains(&s.source_note_id))
            .count();
        if count == 0 {
            self.status = "所选音符没有可删除的 Slide。".into();
            return;
        }
        self.push_undo();
        self.slides.retain(|s| !ids.contains(&s.source_note_id));
        self.status = format!("已删除 {count} 个 Slide。");
        self.refresh_warnings();
    }

    fn refresh_warnings(&mut self) {
        let (errors, warnings) = self.validate_for_export();
        let changed = self.warnings != errors || self.nonfatal_warnings != warnings;
        self.warnings = errors;
        self.nonfatal_warnings = warnings;
        if changed {
            // Invalidate stale export confirmation when the underlying issues changed.
            self.pending_export_path = None;
            self.pending_export_warnings.clear();
        }
    }

    fn validate_for_export(&mut self) -> (Vec<String>, Vec<String>) {
        self.conflict_note_ids.clear();
        let Some(project) = &self.project else {
            return (Vec::new(), Vec::new());
        };
        let options = ExportOptions {
            mode: self.export_mode,
        };
        let mut errors = Vec::new();
        let mut warnings = Vec::new();
        match validate_export_with_options(project.as_ref(), &self.slides, &self.config, &options) {
            Ok(report) => {
                for issue in &report.issues {
                    match issue.severity {
                        slide_midi::IssueSeverity::Error => errors.push(issue.message.clone()),
                        slide_midi::IssueSeverity::Warning => warnings.push(issue.message.clone()),
                    }
                }
            }
            Err(e) => errors.push(e),
        }
        for e in &errors {
            if let Some(id) = e
                .split("note #")
                .nth(1)
                .and_then(|s| s.split(|c: char| !c.is_ascii_digit()).next())
                .and_then(|n| n.parse::<u64>().ok())
            {
                self.conflict_note_ids.insert(id);
            }
        }
        if let Some(n) = self.selected_note().cloned() {
            if let Some(s) = self
                .slides
                .iter()
                .find(|x| x.source_note_id == n.id)
                .cloned()
            {
                for w in validate_slide(&project.notes, &n, &s, &self.config) {
                    self.conflict_note_ids.insert(n.id);
                    errors.push(format!("note #{}: {}", n.id, w.message));
                }
            }
        }
        errors.sort();
        errors.dedup();
        warnings.sort();
        warnings.dedup();
        (errors, warnings)
    }

    fn apply_selected_preset(&mut self) {
        let Some(name) = self.preset_selected.clone() else {
            self.preset_message = "请先选择一个预设。".into();
            return;
        };
        let Some(preset) = self.presets.get(&name).cloned() else {
            self.preset_message = format!("预设“{name}”不存在。");
            return;
        };
        self.push_undo();
        self.config.bend_range_semitones = preset.bend_range_semitones;
        self.config.step_ticks = preset.step_ticks.max(1);
        self.config.send_rpn = preset.send_rpn;
        self.default_curve = curve_from_preset(&preset.default_curve);
        self.default_duration = preset.default_duration.max(1);
        self.config_baseline = self.config.clone();
        if self.selected_note_id.is_some() {
            self.sync_draft_from_selection();
        }
        self.refresh_warnings();
        self.status = format!("已加载预设：{name}");
        self.preset_message = format!("已应用预设：{name}");
    }

    fn save_current_preset(&mut self) {
        let name = self.preset_new_name.trim().to_string();
        if name.is_empty() {
            self.preset_message = "请输入预设名称。".into();
            return;
        }
        let preset = Preset {
            bend_range_semitones: self.config.bend_range_semitones,
            step_ticks: self.config.step_ticks,
            send_rpn: self.config.send_rpn,
            default_curve: curve_to_preset(self.default_curve),
            default_duration: self.default_duration,
        };
        self.presets.insert(name.clone(), preset);
        self.preset_selected = Some(name.clone());
        let file = PresetFile {
            presets: self.presets.clone(),
        };
        let text = match toml::to_string_pretty(&file) {
            Ok(text) => text,
            Err(e) => {
                self.preset_message = format!("预设序列化失败：{e}");
                return;
            }
        };
        let path = preset_path();
        let dir = path.parent().unwrap_or_else(|| Path::new("."));
        let result = std::fs::create_dir_all(dir).and_then(|_| std::fs::write(&path, text));
        self.preset_message = match result {
            Ok(_) => format!("已保存预设“{name}”到 {}", path.display()),
            Err(e) => format!("预设保存失败：{e}"),
        };
    }

    fn import_midi(&mut self) {
        let Some(path) = rfd::FileDialog::new()
            .add_filter("MIDI", &["mid", "midi"])
            .pick_file()
        else {
            return;
        };
        let bytes = match std::fs::read(&path) {
            Ok(bytes) => bytes,
            Err(e) => {
                self.status = format!("读取文件失败：{e}");
                return;
            }
        };
        let mut proj = match import_smf(&bytes) {
            Ok(proj) => proj,
            Err(e) => {
                self.status = format!("导入失败：{e}");
                return;
            }
        };
        self.push_undo();
        proj.imported_path = Some(path.display().to_string());
        proj.name = path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("Imported MIDI")
            .to_string();
        self.status = format!(
            "已导入：{}（notes={}, ppq={}, tracks={}）",
            proj.name,
            proj.notes.len(),
            proj.ppq,
            proj.tracks_raw.len()
        );
        self.import_path = Some(path.clone());
        self.pending_export_path = None;
        self.pending_export_warnings.clear();
        self.project = Some(Arc::new(proj));
        self.slides.clear();
        self.selected_note_id = None;
        self.selected_notes.clear();
        self.selection_anchor = None;
        self.channel_filter = None;
        self.track_filter = None;
        self.conflict_note_ids.clear();
        self.warnings.clear();
        self.nonfatal_warnings.clear();
        self.pending_export_path = None;
        self.pending_export_warnings.clear();
        if let Some(n) = self.project.as_ref().and_then(|p| p.notes.first()) {
            self.pitch_center = n.pitch as i32;
            self.batch_channel = n.channel;
        }
    }

    fn export_midi(&mut self) {
        if self.project.is_none() {
            self.status = "请先导入 MIDI 文件。".into();
            return;
        }
        let (errors, warnings) = self.validate_for_export();
        self.warnings = errors.clone();
        self.nonfatal_warnings = warnings.clone();
        if !errors.is_empty() {
            self.pending_export_path = None;
            self.pending_export_warnings.clear();
            let detail = errors
                .iter()
                .take(3)
                .cloned()
                .collect::<Vec<_>>()
                .join("；");
            self.status = format!(
                "已阻止导出：校验发现 {} 个错误（涉及 {} 个音符）。{}{}",
                errors.len(),
                self.conflict_note_ids.len(),
                detail,
                if errors.len() > 3 { " …" } else { "" }
            );
            return;
        }
        let Some(path) = rfd::FileDialog::new()
            .add_filter("MIDI", &["mid", "midi"])
            .set_file_name("slide_export.mid")
            .save_file()
        else {
            return;
        };
        if !warnings.is_empty() {
            // keep non-fatal warnings visible and ask for confirmation on next click
            self.pending_export_path = Some(path);
            self.pending_export_warnings = warnings.clone();
            self.status = format!(
                "导出前警告（{} 条）：{}。再次点击\"确认导出(忽略警告)\"继续，或修改设置。",
                warnings.len(),
                warnings
                    .iter()
                    .take(2)
                    .cloned()
                    .collect::<Vec<_>>()
                    .join("；")
            );
            return;
        }
        self.do_export(path, Vec::new());
    }

    fn confirm_pending_export(&mut self) {
        let Some(path) = self.pending_export_path.take() else {
            self.status = "没有待确认的导出。".into();
            return;
        };
        // Revalidate in case config/slides changed after the warning was shown.
        let (errors, warnings) = self.validate_for_export();
        self.warnings = errors.clone();
        self.nonfatal_warnings = warnings.clone();
        if !errors.is_empty() {
            self.pending_export_warnings.clear();
            self.status = "导出前状态已变化：现在存在错误，已阻止导出。请先修复错误。".into();
            return;
        }
        self.pending_export_warnings.clear();
        self.do_export(path, warnings);
    }

    fn do_export(&mut self, path: PathBuf, warnings: Vec<String>) {
        let options = ExportOptions {
            mode: self.export_mode,
        };
        let result = {
            let Some(project) = &self.project else {
                return;
            };
            export_smf_with_options(project.as_ref(), &self.slides, &self.config, &options)
        };
        match result {
            Ok((bytes, report)) => match std::fs::write(&path, bytes) {
                Ok(_) => {
                    let warn_note = if warnings.is_empty() {
                        String::new()
                    } else {
                        format!("；warnings={}", warnings.len())
                    };
                    self.status = format!(
                        "导出成功：{}（slides={}, pitch points={}{}）",
                        path.display(),
                        report.slides_applied,
                        report.pitch_points_written,
                        warn_note
                    );
                    self.pending_export_path = None;
                    self.pending_export_warnings.clear();
                }
                Err(e) => self.status = format!("写入失败：{e}"),
            },
            Err(e) => self.status = format!("导出失败：{e}"),
        }
    }

    fn ui_top(&mut self, ctx: &egui::Context) {
        egui::TopBottomPanel::top("top_bar").show(ctx, |ui| {
            ui.add_space(4.0);
            ui.horizontal_wrapped(|ui| {
                ui.heading("Sonar Slide Note Helper");
                ui.separator();
                if ui.button("导入 MIDI (Ctrl+O)").clicked() {
                    self.import_midi();
                }
                if ui.button("导出 MIDI (Ctrl+S)").clicked() {
                    self.export_midi();
                }
                if self.pending_export_path.is_some() {
                    if ui.button("确认导出(忽略警告)").clicked() {
                        self.confirm_pending_export();
                    }
                    if ui.button("取消").clicked() {
                        self.pending_export_path = None;
                        self.pending_export_warnings.clear();
                        self.status = "已取消待确认导出。".into();
                    }
                }
                ui.separator();
                if ui.button("撤销 (Ctrl+Z)").clicked() {
                    self.undo();
                }
                if ui.button("重做 (Ctrl+Y)").clicked() {
                    self.redo();
                }
                ui.label(format!(
                    "历史 {}/{}",
                    self.undo_stack.len(),
                    self.redo_stack.len()
                ));
                ui.separator();
                if ui.button("创建/更新 Slide").clicked() {
                    self.create_or_update_slide();
                }
                if ui.button("删除 Slide (Del)").clicked() {
                    self.delete_slide();
                }
                ui.separator();
                ui.label("Bend Range");
                ui.add(
                    egui::DragValue::new(&mut self.config.bend_range_semitones)
                        .speed(0.1)
                        .range(1.0..=48.0)
                        .suffix(" st"),
                );
                ui.label("PB Step");
                ui.add(
                    egui::DragValue::new(&mut self.config.step_ticks)
                        .speed(1.0)
                        .range(1..=480)
                        .suffix(" ticks"),
                );
                if ui
                    .checkbox(&mut self.config.send_rpn, "写入RPN(实测)")
                    .changed()
                {
                    self.refresh_warnings();
                }
                ui.separator();
                ui.label("导出模式");
                let mode_label = match self.export_mode {
                    ExportMode::SeparateSlideTrack => "单独Slide轨道(推荐)",
                    ExportMode::MergeIntoSourceTracks => "并入原轨道(兼容)",
                };
                egui::ComboBox::from_id_salt("export_mode_combo")
                    .selected_text(mode_label)
                    .show_ui(ui, |ui| {
                        if ui
                            .selectable_label(
                                matches!(self.export_mode, ExportMode::SeparateSlideTrack),
                                "单独Slide轨道(推荐)",
                            )
                            .clicked()
                        {
                            self.export_mode = ExportMode::SeparateSlideTrack;
                            self.pending_export_path = None;
                            self.refresh_warnings();
                        }
                        if ui
                            .selectable_label(
                                matches!(self.export_mode, ExportMode::MergeIntoSourceTracks),
                                "并入原轨道(兼容)",
                            )
                            .clicked()
                        {
                            self.export_mode = ExportMode::MergeIntoSourceTracks;
                            self.pending_export_path = None;
                            self.refresh_warnings();
                        }
                    });
                ui.separator();
                if self.warnings.is_empty() && self.nonfatal_warnings.is_empty() {
                    ui.colored_label(egui::Color32::from_rgb(90, 200, 130), "校验: 无问题");
                } else if self.warnings.is_empty() {
                    ui.colored_label(
                        egui::Color32::from_rgb(240, 190, 80),
                        format!(
                            "校验: {} 条警告（可确认导出）",
                            self.nonfatal_warnings.len()
                        ),
                    );
                } else {
                    ui.colored_label(
                        egui::Color32::from_rgb(255, 120, 120),
                        format!(
                            "校验: {} 错误 / {} 警告",
                            self.warnings.len(),
                            self.nonfatal_warnings.len()
                        ),
                    );
                }
            });
            ui.add_space(4.0);
        });
    }

    fn ui_left(&mut self, ctx: &egui::Context) {
        egui::SidePanel::left("inspector")
            .resizable(true)
            .default_width(300.0)
            .width_range(220.0..=420.0)
            .show(ctx, |ui| {
                egui::ScrollArea::vertical()
                    .auto_shrink([false; 2])
                    .show(ui, |ui| {
                        ui.heading("Slide Inspector");
                        ui.separator();

                        ui.collapsing("预设", |ui| {
                            let mut selected = self.preset_selected.clone();
                            let selected_label =
                                selected.clone().unwrap_or_else(|| "（未选择）".into());
                            egui::ComboBox::from_id_salt("preset_combo")
                                .selected_text(selected_label)
                                .show_ui(ui, |ui| {
                                    for name in self.presets.keys() {
                                        ui.selectable_value(
                                            &mut selected,
                                            Some(name.clone()),
                                            name.clone(),
                                        );
                                    }
                                });
                            self.preset_selected = selected;
                            if ui.button("加载/应用预设").clicked() {
                                self.apply_selected_preset();
                            }
                            ui.add_space(4.0);
                            ui.horizontal(|ui| {
                                ui.label("名称");
                                ui.add(
                                    egui::TextEdit::singleline(&mut self.preset_new_name)
                                        .desired_width(140.0),
                                );
                            });
                            if ui.button("保存当前设置为预设").clicked() {
                                self.save_current_preset();
                            }
                            ui.label(&self.preset_message);
                            ui.label(format!(
                            "当前: range={} st, step={} ticks, RPN={}, 默认曲线={}, 默认时长={}",
                            self.config.bend_range_semitones,
                            self.config.step_ticks,
                            self.config.send_rpn,
                            self.default_curve.label(),
                            self.default_duration
                        ));
                        });

                        ui.collapsing("通道/轨道筛选与批量选择", |ui| {
                            let channels = self.present_channels();
                            let tracks = self.present_tracks();
                            let mut filter = self.channel_filter;
                            let filter_label = match filter {
                                Some(ch) => format!("Ch {}", ch + 1),
                                None => "全部通道".to_string(),
                            };
                            egui::ComboBox::from_id_salt("channel_filter_combo")
                                .selected_text(filter_label)
                                .show_ui(ui, |ui| {
                                    ui.selectable_value(&mut filter, None, "全部通道");
                                    for ch in &channels {
                                        ui.selectable_value(
                                            &mut filter,
                                            Some(*ch),
                                            format!("Ch {}", ch + 1),
                                        );
                                    }
                                });
                            self.channel_filter = filter;

                            let mut tfilter = self.track_filter;
                            let tlabel = match tfilter {
                                Some(t) => self.track_label(t),
                                None => "全部轨道".to_string(),
                            };
                            egui::ComboBox::from_id_salt("track_filter_combo")
                                .selected_text(tlabel)
                                .show_ui(ui, |ui| {
                                    ui.selectable_value(&mut tfilter, None, "全部轨道");
                                    for t in &tracks {
                                        let label = self.track_label(*t);
                                        ui.selectable_value(&mut tfilter, Some(*t), label);
                                    }
                                });
                            self.track_filter = tfilter;
                            ui.label("Piano Roll 按通道/轨道筛选显示；Ctrl 多选，Shift 范围选择。");

                            ui.horizontal_wrapped(|ui| {
                                if ui.button("全选(可见)").clicked() {
                                    self.select_all_visible();
                                }
                                if ui.button("清空选择").clicked() {
                                    self.clear_selection();
                                }
                            });
                            let mut batch_channel = self.batch_channel;
                            let batch_label = format!("Ch {}", batch_channel + 1);
                            egui::ComboBox::from_id_salt("batch_channel_combo")
                                .selected_text(batch_label)
                                .show_ui(ui, |ui| {
                                    for ch in &channels {
                                        ui.selectable_value(
                                            &mut batch_channel,
                                            *ch,
                                            format!("Ch {}", ch + 1),
                                        );
                                    }
                                    if channels.is_empty() {
                                        for ch in 0u8..16 {
                                            ui.selectable_value(
                                                &mut batch_channel,
                                                ch,
                                                format!("Ch {}", ch + 1),
                                            );
                                        }
                                    }
                                });
                            self.batch_channel = batch_channel;
                            if ui.button("选择该通道全部音符").clicked() {
                                self.select_channel(self.batch_channel);
                            }
                            ui.label(format!("已选 {} 个音符", self.selected_notes.len()));

                            ui.separator();
                            if ui.button("应用到所选音符（批量）").clicked() {
                                self.apply_slide_to_selected();
                            }
                            ui.label(
                                "批量应用使用当前草稿偏移：目标音高 = 各音符原音高 + 当前偏移。",
                            );
                            if ui.button("删除所选音符的 Slide").clicked() {
                                self.delete_slide();
                            }
                        });

                        ui.separator();

                        if let Some(note) = self.selected_note().cloned() {
                            ui.label(format!(
                                "选中音符: #{}  pitch={}  vel={}",
                                note.id,
                                note_name(note.pitch),
                                note.velocity
                            ));
                            ui.label(format!(
                                "Start: {}  End: {}  Len: {} ticks",
                                note.start_tick,
                                note.end_tick,
                                note.end_tick.saturating_sub(note.start_tick)
                            ));
                            ui.label(format!("Channel: {}", note.channel + 1));
                            if let Some(project) = &self.project {
                                let name = project
                                    .track_names
                                    .get(note.track_index)
                                    .cloned()
                                    .unwrap_or_default();
                                let label = if name.trim().is_empty() {
                                    format!("Track: {}", note.track_index + 1)
                                } else {
                                    format!("Track: {} ({})", note.track_index + 1, name)
                                };
                                ui.label(label);
                            }
                            if self.conflict_note_ids.contains(&note.id) {
                                ui.colored_label(
                                    egui::Color32::from_rgb(255, 110, 110),
                                    "该音符存在冲突，请检查底部校验信息",
                                );
                            }
                            ui.separator();

                            ui.label("目标音高 (MIDI)");
                            ui.add(
                                egui::DragValue::new(&mut self.draft_target_pitch)
                                    .speed(1.0)
                                    .range(0..=127),
                            );
                            ui.label(format!(
                                "目标: {}",
                                note_name(self.draft_target_pitch.clamp(0, 127) as u8)
                            ));
                            let delta = self.draft_target_pitch - note.pitch as i16;
                            ui.label(format!("偏移: {delta:+} semitones"));

                            ui.add_space(6.0);
                            ui.label("滑音时长 (ticks)");
                            ui.add(
                                egui::DragValue::new(&mut self.draft_duration_ticks)
                                    .speed(1.0)
                                    .range(1..=8192),
                            );

                            ui.add_space(6.0);
                            ui.label("曲线");
                            egui::ComboBox::from_id_salt("curve_combo")
                                .selected_text(self.draft_curve.label())
                                .show_ui(ui, |ui| {
                                    for c in CurveType::ALL {
                                        ui.selectable_value(&mut self.draft_curve, c, c.label());
                                    }
                                });

                            ui.add_space(8.0);
                            if ui.button("应用到选中音符").clicked() {
                                self.create_or_update_slide();
                            }
                            if self.selected_slide_index().is_some() {
                                ui.colored_label(
                                    egui::Color32::from_rgb(120, 90, 200),
                                    "该音符已有 Slide（会更新）",
                                );
                            }

                            ui.separator();
                            ui.label("Pitch Preview");
                            let preview = self.preview_points_for_selected();
                            let (rect, _) = ui.allocate_exact_size(
                                egui::vec2(ui.available_width().max(180.0), 140.0),
                                egui::Sense::hover(),
                            );
                            let painter = ui.painter_at(rect);
                            painter.rect_filled(rect, 4.0, egui::Color32::from_rgb(28, 28, 32));
                            painter.rect_stroke(
                                rect,
                                4.0,
                                egui::Stroke::new(1.0, egui::Color32::from_gray(70)),
                            );
                            if preview.len() >= 2 {
                                let min_v = *preview.iter().min().unwrap() as f32;
                                let max_v = *preview.iter().max().unwrap() as f32;
                                let span = (max_v - min_v).max(1.0);
                                let n = preview.len() as f32;
                                let mut pts = Vec::new();
                                for (i, v) in preview.iter().enumerate() {
                                    let x = rect.left() + rect.width() * (i as f32 / (n - 1.0));
                                    let y = rect.bottom()
                                        - rect.height() * ((*v as f32 - min_v) / span);
                                    pts.push(egui::pos2(x, y));
                                }
                                painter.add(egui::Shape::line(
                                    pts,
                                    egui::Stroke::new(2.0, egui::Color32::from_rgb(180, 120, 255)),
                                ));
                                if min_v <= 8192.0 && 8192.0 <= max_v {
                                    let y =
                                        rect.bottom() - rect.height() * ((8192.0 - min_v) / span);
                                    painter.line_segment(
                                        [egui::pos2(rect.left(), y), egui::pos2(rect.right(), y)],
                                        egui::Stroke::new(1.0, egui::Color32::from_gray(90)),
                                    );
                                }
                            } else {
                                painter.text(
                                    rect.center(),
                                    egui::Align2::CENTER_CENTER,
                                    "无预览",
                                    egui::FontId::proportional(14.0),
                                    egui::Color32::GRAY,
                                );
                            }
                        } else {
                            ui.label("未选择音符。请在右侧 Piano Roll 点击音符。");
                            ui.separator();
                            ui.label("使用步骤：");
                            ui.label("1. 导入 Sonar 导出的 MIDI");
                            ui.label("2. 点击音符并设置目标音高/时长/曲线（可多选批量应用）");
                            ui.label("3. 创建 Slide 后导出新 MIDI（有冲突时导出会被阻止）");
                            ui.label("4. 导入 Sonar 新轨道试听");
                        }

                        ui.separator();
                        ui.heading("视图");
                        ui.label("水平缩放 (px/tick)");
                        ui.add(egui::Slider::new(&mut self.pixels_per_tick, 0.03..=1.2));
                        ui.label("垂直缩放 (px/semitone)");
                        ui.add(egui::Slider::new(&mut self.pixels_per_semitone, 8.0..=28.0));
                        ui.label("音高中心");
                        ui.add(
                            egui::DragValue::new(&mut self.pitch_center)
                                .speed(1.0)
                                .range(0..=127),
                        );
                    });
            });
    }

    fn preview_points_for_selected(&self) -> Vec<u16> {
        let Some(note) = self.selected_note() else {
            return Vec::new();
        };
        let slide = SlideNote {
            source_note_id: note.id,
            target_pitch: self.draft_target_pitch.clamp(0, 127) as u8,
            duration_ticks: self.draft_duration_ticks.max(1),
            curve_type: self.draft_curve,
        };
        generate_pitch_bend_points(note, &slide, &self.config)
            .into_iter()
            .map(|p| p.value_14)
            .collect()
    }

    fn ui_bottom(&mut self, ctx: &egui::Context) {
        egui::TopBottomPanel::bottom("bottom_status")
            .resizable(true)
            .default_height(140.0)
            .height_range(90.0..=280.0)
            .show(ctx, |ui| {
                ui.add_space(4.0);
                ui.horizontal_wrapped(|ui| {
                    ui.label("状态：");
                    ui.label(&self.status);
                });
                ui.separator();
                ui.horizontal_wrapped(|ui| {
                    ui.label("导出前检查：");
                    if self.warnings.is_empty() && self.nonfatal_warnings.is_empty() {
                        ui.colored_label(
                            egui::Color32::from_rgb(90, 200, 130),
                            "无问题，可安全导出",
                        );
                    } else if self.warnings.is_empty() {
                        ui.colored_label(
                            egui::Color32::from_rgb(240, 190, 80),
                            format!("{} 条警告（可确认后导出）", self.nonfatal_warnings.len()),
                        );
                    } else {
                        ui.colored_label(
                            egui::Color32::from_rgb(255, 120, 120),
                            format!(
                                "{} 个错误 / {} 个警告（错误将阻止导出）",
                                self.warnings.len(),
                                self.nonfatal_warnings.len()
                            ),
                        );
                    }
                });
                ui.label("校验/冲突明细：");
                egui::ScrollArea::vertical()
                    .auto_shrink([false; 2])
                    .show(ui, |ui| {
                        if self.warnings.is_empty() && self.nonfatal_warnings.is_empty() {
                            ui.colored_label(
                                egui::Color32::from_rgb(90, 180, 120),
                                "无问题（当前配置下）",
                            );
                        } else {
                            for w in &self.warnings {
                                ui.colored_label(
                                    egui::Color32::from_rgb(255, 120, 120),
                                    format!("• [错误] {w}"),
                                );
                            }
                            for w in &self.nonfatal_warnings {
                                ui.colored_label(
                                    egui::Color32::from_rgb(240, 190, 80),
                                    format!("• [警告] {w}"),
                                );
                            }
                        }
                    });
            });
    }

    fn ui_center(&mut self, ctx: &egui::Context) {
        let modifiers = ctx.input(|input| input.modifiers);
        egui::CentralPanel::default().show(ctx, |ui| {
            self.ensure_view_defaults();
            ui.horizontal_wrapped(|ui| {
                ui.label("Piano Roll（可滚动；窗口自适应）");
                if let Some(p) = &self.project {
                    ui.separator();
                    ui.label(format!("文件: {}", p.name));
                    ui.label(format!("PPQ: {}", p.ppq));
                    ui.label(format!(
                        "Notes: {} (已选 {})",
                        p.notes.len(),
                        self.selected_notes.len()
                    ));
                    ui.label(format!("Slides: {}", self.slides.len()));
                    ui.separator();
                    match self.channel_filter {
                        Some(ch) => ui.label(format!("通道筛选: Ch {}", ch + 1)),
                        None => ui.label("通道筛选: 全部"),
                    };
                }
            });
            ui.separator();

            if self.project.is_none() {
                ui.centered_and_justified(|ui| {
                    ui.label("请先导入 MIDI 文件（顶部“导入 MIDI”或 Ctrl+O）。\n导入后这里会显示 Piano Roll，窗口大小变化时自动适应。");
                });
                return;
            }
            let project_ref = self.project.as_ref().unwrap();
            let ppq = project_ref.ppq.max(1) as u64;

            let avail = ui.available_size();
            let roll_height = avail.y.max(200.0);
            let roll_width = avail.x.max(200.0);

            let total_ticks = project_ref
                .notes
                .iter()
                .map(|n| n.end_tick.max(n.start_tick + 1))
                .max()
                .unwrap_or(ppq * 8)
                + ppq * 2;
            let content_width = (total_ticks as f32 * self.pixels_per_tick).max(roll_width - 70.0);
            let lanes = 36i32; // visible semitone lanes
            let content_height = (lanes as f32 * self.pixels_per_semitone).max(roll_height);

            let key_width = 58.0f32;
            let header_h = 24.0f32;

            egui::ScrollArea::both()
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    let desired = egui::vec2(key_width + content_width, header_h + content_height);
                    let (rect, response) = ui.allocate_exact_size(desired, egui::Sense::click_and_drag());
                    let painter = ui.painter_at(rect);

                    painter.rect_filled(rect, 0.0, egui::Color32::from_rgb(24, 24, 28));
                    let roll_rect = egui::Rect::from_min_max(
                        egui::pos2(rect.left() + key_width, rect.top() + header_h),
                        rect.max,
                    );
                    painter.rect_filled(roll_rect, 0.0, egui::Color32::from_rgb(30, 30, 36));

                    let top_pitch = self.pitch_center + lanes / 2;
                    let y_for_pitch = |p: i32| -> f32 {
                        let row = (top_pitch - p) as f32;
                        roll_rect.top() + row * self.pixels_per_semitone
                    };
                    let x_for_tick = |t: u64| -> f32 {
                        roll_rect.left() + (t as f32) * self.pixels_per_tick
                    };

                    let mut p = top_pitch - lanes;
                    while p <= top_pitch {
                        let y = y_for_pitch(p);
                        if y >= roll_rect.top() - self.pixels_per_semitone && y <= roll_rect.bottom() + self.pixels_per_semitone {
                            let is_black = matches!(p.rem_euclid(12), 1 | 3 | 6 | 8 | 10);
                            let lane_rect = egui::Rect::from_min_max(
                                egui::pos2(roll_rect.left(), y),
                                egui::pos2(roll_rect.right(), y + self.pixels_per_semitone),
                            );
                            painter.rect_filled(
                                lane_rect,
                                0.0,
                                if is_black { egui::Color32::from_rgb(26, 26, 32) } else { egui::Color32::from_rgb(34, 34, 40) },
                            );
                            painter.line_segment(
                                [egui::pos2(rect.left(), y + self.pixels_per_semitone), egui::pos2(rect.right(), y + self.pixels_per_semitone)],
                                egui::Stroke::new(1.0, egui::Color32::from_rgb(45, 45, 52)),
                            );
                            let key_rect = egui::Rect::from_min_max(egui::pos2(rect.left(), y), egui::pos2(roll_rect.left(), y + self.pixels_per_semitone));
                            painter.rect_filled(key_rect, 0.0, if is_black { egui::Color32::from_rgb(50,50,58) } else { egui::Color32::from_rgb(78,78,88) });
                            if p.rem_euclid(12) == 0 || self.pixels_per_semitone >= 12.0 {
                                painter.text(key_rect.left_center() + egui::vec2(4.0, 0.0), egui::Align2::LEFT_CENTER, note_name(p.clamp(0,127) as u8), egui::FontId::proportional(11.0), egui::Color32::from_gray(220));
                            }
                        }
                        p += 1;
                    }

                    let mut t: u64 = 0;
                    while t <= total_ticks {
                        let x = x_for_tick(t);
                        if x >= roll_rect.left() && x <= roll_rect.right() {
                            let is_bar = (t / ppq).is_multiple_of(4);
                            painter.line_segment(
                                [egui::pos2(x, roll_rect.top()), egui::pos2(x, roll_rect.bottom())],
                                egui::Stroke::new(if is_bar { 1.5 } else { 1.0 }, if is_bar { egui::Color32::from_rgb(80,80,95) } else { egui::Color32::from_rgb(50,50,60) }),
                            );
                            painter.text(egui::pos2(x + 2.0, rect.top() + 4.0), egui::Align2::LEFT_TOP, format!("{}", t / ppq), egui::FontId::proportional(10.0), egui::Color32::from_gray(160));
                        }
                        t = t.saturating_add(ppq);
                    }

                    let mut clicked_note: Option<(u64, Modifiers)> = None;
                    for note in &self.project.as_ref().unwrap().notes {
                        if !self.channel_filter.is_none_or(|ch| ch == note.channel) {
                            continue;
                        }
                        if !self.track_filter.is_none_or(|t| t == note.track_index) {
                            continue;
                        }
                        let x0 = x_for_tick(note.start_tick);
                        let x1 = x_for_tick(note.end_tick).max(x0 + 3.0);
                        let y0 = y_for_pitch(note.pitch as i32);
                        let y1 = y0 + self.pixels_per_semitone;
                        let note_rect = egui::Rect::from_min_max(egui::pos2(x0, y0 + 1.0), egui::pos2(x1, y1 - 1.0));
                        if !note_rect.intersects(roll_rect) { continue; }
                        let selected = self.selected_notes.contains(&note.id);
                        let has_slide = self.slides.iter().any(|s| s.source_note_id == note.id);
                        let conflicting = self.conflict_note_ids.contains(&note.id);
                        let fill = note_fill_color(note.channel, has_slide, conflicting);
                        painter.rect_filled(note_rect, 2.0, fill);
                        let stroke = if conflicting {
                            egui::Stroke::new(2.5, egui::Color32::from_rgb(255, 70, 70))
                        } else if selected {
                            egui::Stroke::new(2.0, egui::Color32::from_rgb(255, 170, 60))
                        } else {
                            egui::Stroke::new(1.0, egui::Color32::from_rgb(20, 20, 20))
                        };
                        painter.rect_stroke(note_rect, 2.0, stroke);
                        if note_rect.width() > 28.0 {
                            painter.text(note_rect.left_center() + egui::vec2(4.0, 0.0), egui::Align2::LEFT_CENTER, note_name(note.pitch), egui::FontId::proportional(10.0), egui::Color32::WHITE);
                        }

                        if let Some(slide) = self.slides.iter().find(|s| s.source_note_id == note.id).cloned() {
                            let sx = note_rect.left();
                            let ex = x_for_tick(note.start_tick.saturating_add(slide.duration_ticks)).max(sx + 8.0);
                            let samples = 24usize;
                            let mut pts = Vec::with_capacity(samples + 1);
                            for i in 0..=samples {
                                let u = i as f32 / samples as f32;
                                let shifted = curve_value(slide.curve_type, u);
                                let pitch_f = note.pitch as f32
                                    + (slide.target_pitch as f32 - note.pitch as f32) * shifted;
                                let x = sx + (ex - sx) * u;
                                let y = roll_rect.top()
                                    + (top_pitch as f32 - pitch_f) * self.pixels_per_semitone;
                                pts.push(egui::pos2(x, y));
                            }
                            let line_color = if conflicting {
                                egui::Color32::from_rgb(255, 90, 90)
                            } else {
                                egui::Color32::from_rgb(255, 210, 120)
                            };
                            painter.add(egui::Shape::line(pts, egui::Stroke::new(2.0, line_color)));
                            let ty = y_for_pitch(slide.target_pitch as i32) + self.pixels_per_semitone * 0.5;
                            painter.circle_filled(egui::pos2(ex, ty), 4.0, line_color);
                            painter.text(egui::pos2(ex + 4.0, ty - 8.0), egui::Align2::LEFT_CENTER, note_name(slide.target_pitch), egui::FontId::proportional(10.0), egui::Color32::from_rgb(255, 220, 150));
                        }

                        if response.clicked() {
                            if let Some(pos) = response.interact_pointer_pos() {
                                if note_rect.contains(pos) {
                                    clicked_note = Some((note.id, modifiers));
                                }
                            }
                        }
                    }

                    if let Some((id, mods)) = clicked_note {
                        let primary_changed = self.selected_note_id != Some(id);
                        self.select_note_with_modifiers(id, mods);
                        if primary_changed {
                            self.sync_draft_from_selection();
                        }
                    }

                    if response.dragged() {
                        if let Some(pos) = response.interact_pointer_pos() {
                            if roll_rect.contains(pos) {
                                if let Some(note_id) = self.selected_note_id {
                                    if let Some(note) = self.project.as_ref().unwrap().notes.iter().find(|n| n.id == note_id) {
                                        let rel_y = (pos.y - roll_rect.top()).clamp(0.0, roll_rect.height() - 1.0);
                                        let row = (rel_y / self.pixels_per_semitone).floor() as i32;
                                        let pitch = (top_pitch - row).clamp(0, 127) as i16;
                                        let tick = ((pos.x - roll_rect.left()) / self.pixels_per_tick).max(0.0) as u64;
                                        self.draft_target_pitch = pitch;
                                        if tick > note.start_tick {
                                            self.draft_duration_ticks = (tick - note.start_tick).max(1);
                                        }
                                    }
                                }
                            }
                        }
                    }
                    if response.drag_stopped() && self.selected_note_id.is_some() {
                        self.create_or_update_slide();
                    }

                    painter.rect_stroke(roll_rect, 0.0, egui::Stroke::new(1.0, egui::Color32::from_gray(70)));
                });
        });
    }
}

impl eframe::App for SlideApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.ensure_view_defaults();
        self.handle_shortcuts(ctx);

        if self.config != self.config_baseline {
            let old_config = self.config_baseline.clone();
            let mut snap = self.snapshot();
            snap.config = old_config;
            self.undo_stack.push(snap);
            if self.undo_stack.len() > MAX_HISTORY {
                self.undo_stack.remove(0);
            }
            self.redo_stack.clear();
            self.config_baseline = self.config.clone();
            self.refresh_warnings();
        }

        self.ui_top(ctx);
        self.ui_left(ctx);
        self.ui_bottom(ctx);
        self.ui_center(ctx);

        self.config_baseline = self.config.clone();
    }
}

fn note_name(pitch: u8) -> String {
    const NAMES: [&str; 12] = [
        "C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B",
    ];
    let p = pitch.min(127);
    let name = NAMES[(p % 12) as usize];
    let octave = (p as i32 / 12) - 1;
    format!("{name}{octave}")
}

fn curve_to_preset(curve: CurveType) -> String {
    format!("{curve:?}")
}

fn curve_from_preset(value: &str) -> CurveType {
    match value {
        "Linear" => CurveType::Linear,
        "EaseIn" => CurveType::EaseIn,
        "EaseOut" => CurveType::EaseOut,
        "Smoothstep" => CurveType::Smoothstep,
        _ => CurveType::EaseInOut,
    }
}

fn builtin_presets() -> BTreeMap<String, Preset> {
    let mut presets = BTreeMap::new();
    presets.insert(
        "默认 12st".to_string(),
        Preset {
            bend_range_semitones: 12.0,
            step_ticks: 24,
            send_rpn: false,
            default_curve: curve_to_preset(CurveType::EaseInOut),
            default_duration: 240,
        },
    );
    presets.insert(
        "窄范围 2st".to_string(),
        Preset {
            bend_range_semitones: 2.0,
            step_ticks: 12,
            send_rpn: true,
            default_curve: curve_to_preset(CurveType::Smoothstep),
            default_duration: 120,
        },
    );
    presets.insert(
        "长滑音 480ticks".to_string(),
        Preset {
            bend_range_semitones: 12.0,
            step_ticks: 48,
            send_rpn: false,
            default_curve: curve_to_preset(CurveType::EaseIn),
            default_duration: 480,
        },
    );
    presets
}

fn preset_path() -> PathBuf {
    let relative = PathBuf::from("config").join("presets.toml");
    if let Ok(cwd) = std::env::current_dir() {
        let p = cwd.join(&relative);
        if p.exists() || p.parent().is_some_and(|d| d.is_dir()) {
            return p;
        }
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            return dir.join(&relative);
        }
    }
    relative
}

fn load_presets() -> (BTreeMap<String, Preset>, String) {
    let path = preset_path();
    match std::fs::read_to_string(&path) {
        Ok(text) => match toml::from_str::<PresetFile>(&text) {
            Ok(file) if !file.presets.is_empty() => {
                let count = file.presets.len();
                (file.presets, format!("已加载 {count} 个预设"))
            }
            Ok(_) => (builtin_presets(), "预设文件为空，使用内置预设".into()),
            Err(e) => (
                builtin_presets(),
                format!("预设解析失败（{e}），使用内置预设"),
            ),
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => (
            builtin_presets(),
            format!("未找到 {}，使用内置预设", path.display()),
        ),
        Err(e) => (
            builtin_presets(),
            format!("预设读取失败（{e}），使用内置预设"),
        ),
    }
}

fn note_fill_color(channel: u8, has_slide: bool, conflicting: bool) -> egui::Color32 {
    if conflicting {
        return egui::Color32::from_rgb(170, 55, 60);
    }
    let (r, g, b) = CHANNEL_COLORS[(channel as usize) % CHANNEL_COLORS.len()];
    if has_slide {
        let mix = |a: u8, b: u8| -> u8 { ((a as u16 * 7 + b as u16 * 3) / 10) as u8 };
        egui::Color32::from_rgb(mix(r, 180), mix(g, 110), mix(b, 230))
    } else {
        egui::Color32::from_rgb(r, g, b)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preset_toml_roundtrip() {
        let preset = Preset {
            bend_range_semitones: 2.5,
            step_ticks: 48,
            send_rpn: true,
            default_curve: curve_to_preset(CurveType::Smoothstep),
            default_duration: 480,
        };
        let mut presets = BTreeMap::new();
        presets.insert("测试".to_string(), preset);
        let text = toml::to_string_pretty(&PresetFile { presets }).unwrap();
        let loaded: PresetFile = toml::from_str(&text).unwrap();
        let p = &loaded.presets["测试"];
        assert_eq!(p.bend_range_semitones, 2.5);
        assert_eq!(p.step_ticks, 48);
        assert!(p.send_rpn);
        assert_eq!(curve_from_preset(&p.default_curve), CurveType::Smoothstep);
        assert_eq!(p.default_duration, 480);
    }

    #[test]
    fn sample_preset_file_parses() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../config/presets.toml");
        let text = std::fs::read_to_string(path).unwrap();
        let file: PresetFile = toml::from_str(&text).unwrap();
        assert_eq!(file.presets.len(), 3);
        assert!(file.presets.values().all(|p| p.default_duration > 0));
    }

    #[test]
    fn curve_preset_labels_roundtrip() {
        for curve in CurveType::ALL {
            assert_eq!(curve_from_preset(&curve_to_preset(curve)), curve);
        }
    }

    #[test]
    fn undo_redo_restores_slide_edit() {
        let mut app = SlideApp::default();
        app.project = Some(Arc::new(MidiProject {
            notes: vec![MidiNote {
                id: 1,
                pitch: 60,
                velocity: 100,
                start_tick: 0,
                end_tick: 480,
                channel: 0,
                track_index: 0,
            }],
            ..MidiProject::default()
        }));
        app.push_undo();
        app.slides.push(SlideNote {
            source_note_id: 1,
            target_pitch: 62,
            duration_ticks: 240,
            curve_type: CurveType::Linear,
        });
        assert_eq!(app.slides.len(), 1);
        app.undo();
        assert!(app.slides.is_empty());
        app.redo();
        assert_eq!(app.slides.len(), 1);
        assert_eq!(app.slides[0].target_pitch, 62);
    }
}
