use nice_plug::prelude::*;
use nice_plug::midi::{Channel, Key, VoiceID};
use nice_plug::context::gui::GuiContext;
use nice_plug::editor::dpi::{LogicalSize, Size};
use nice_plug_egui::widgets::ParamSlider;
use nice_plug_egui::{
    baseview, create_egui_editor, EguiEditor, EguiEditorState, EguiNiceSettings, Frame, NiceEguiApp,
    RepaintNotifier,
};
use std::sync::Arc;

/// egui 调试界面：三个参数滑块 + S 曲线预览 + 路由提示。窗口可缩放（最小 420×280）。
pub struct ChordGlideUi {
    params: Arc<ChordGlideParams>,
    gui_ctx: Option<GuiContext>,
}

impl NiceEguiApp for ChordGlideUi {
    fn build(
        &mut self,
        _egui_ctx: egui::Context,
        nice_gui_ctx: GuiContext,
        _frame: &mut Frame,
    ) -> Result<(), baseview::HandlerError> {
        self.gui_ctx = Some(nice_gui_ctx);
        Ok(())
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut Frame) {
        let Some(gui_ctx) = self.gui_ctx.as_ref() else { return };
        let setter = gui_ctx.param_setter();

        ui.horizontal(|ui| {
            ui.heading("ChordGlide");
            ui.label(
                egui::RichText::new("S-curve chord glide → MPE")
                    .weak()
                    .size(12.0),
            );
        });
        ui.label(
            egui::RichText::new(
                "MIDI in: chord notes · MIDI out: notes + per-voice pitch bend (CH2–CH13)",
            )
            .size(11.0)
            .weak(),
        );
        ui.add_space(8.0);

        ui.add(ParamSlider::for_param(&self.params.glide_ms, &setter));
        ui.add(ParamSlider::for_param(&self.params.bend_range, &setter));
        ui.add(ParamSlider::for_param(&self.params.capture_ms, &setter));

        ui.add_space(8.0);

        // S 曲线预览
        let height = 88.0;
        let width = ui.available_width().max(160.0);
        let (rect, _) = ui.allocate_exact_size(egui::vec2(width, height), egui::Sense::hover());
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, 4.0, egui::Color32::from_rgb(22, 24, 28));
        let inner = rect.shrink(12.0);
        let curve_color = egui::Color32::from_rgb(232, 163, 61);
        let stroke = egui::Stroke::new(2.0, curve_color);
        let mut pts = Vec::with_capacity(49);
        for i in 0..=48 {
            let x = i as f32 / 48.0;
            let s = x * x * (3.0 - 2.0 * x);
            let px = inner.left() + x * inner.width();
            let py = inner.bottom() - s * inner.height();
            pts.push(egui::pos2(px, py));
        }
        // 中线（起点/终点参考）
        let guide = egui::Stroke::new(1.0, egui::Color32::from_gray(70));
        painter.line_segment(
            [
                egui::pos2(inner.left(), inner.bottom()),
                egui::pos2(inner.right(), inner.top()),
            ],
            egui::Stroke::new(1.0, egui::Color32::from_gray(60)),
        );
        painter.add(egui::Shape::line(pts, stroke));
        painter.text(
            inner.left_top() + egui::vec2(2.0, 0.0),
            egui::Align2::LEFT_TOP,
            format!(
                "smoothstep  ·  glide {:.0} ms  ·  bend ±{:.0} st  ·  capture {:.0} ms",
                self.params.glide_ms.value(),
                self.params.bend_range.value(),
                self.params.capture_ms.value()
            ),
            egui::FontId::proportional(11.0),
            egui::Color32::from_gray(150),
        );
        // 两条端线
        painter.line_segment(
            [
                egui::pos2(inner.left(), inner.bottom()),
                egui::pos2(inner.right(), inner.bottom()),
            ],
            guide,
        );
        painter.line_segment(
            [
                egui::pos2(inner.left(), inner.bottom()),
                egui::pos2(inner.left(), inner.top()),
            ],
            guide,
        );

        ui.add_space(6.0);
        ui.label(
            egui::RichText::new(
                "Cakewalk 接线：MIDI 轨 → ChordGlide（Enable MIDI output）→ 第二条 MIDI 轨（Input=ChordGlide, Output=Vital, Input Echo 开）→ Vital（MPE on, bend 48）",
            )
            .size(11.0)
            .color(egui::Color32::from_gray(150)),
        );
    }

    fn editor_closed(&mut self) {
        self.gui_ctx = None;
    }
}


#[derive(Params)]
pub struct ChordGlideParams {
    #[id = "glide_ms"]
    pub glide_ms: FloatParam,
    #[id = "bend_range"]
    pub bend_range: FloatParam,
    #[id = "capture_ms"]
    pub capture_ms: FloatParam,
}

impl Default for ChordGlideParams {
    fn default() -> Self {
        Self {
            glide_ms: FloatParam::new(
                "Glide Time",
                300.0,
                FloatRange::Linear {
                    min: 20.0,
                    max: 2000.0,
                },
            )
            .with_unit("ms"),
            bend_range: FloatParam::new(
                "Bend Range",
                48.0,
                FloatRange::Linear { min: 1.0, max: 96.0 },
            )
            .with_unit("st"),
            capture_ms: FloatParam::new(
                "Capture Window",
                30.0,
                FloatRange::Linear {
                    min: 10.0,
                    max: 200.0,
                },
            )
            .with_unit("ms"),
        }
    }
}

pub struct ChordGlide {
    params: Arc<ChordGlideParams>,
    engine: cg_core::Engine,
    sr: f32,
}

impl Default for ChordGlide {
    fn default() -> Self {
        Self {
            params: Arc::new(ChordGlideParams::default()),
            engine: cg_core::Engine::new(48000.0, 48.0, 300.0, 30.0),
            sr: 48000.0,
        }
    }
}

impl Plugin for ChordGlide {
    const NAME: &'static str = "ChordGlide";
    const VENDOR: &'static str = "ChordGlide";
    const URL: &'static str = "https://example.com";
    const EMAIL: &'static str = "dev@example.com";
    const VERSION: &'static str = env!("CARGO_PKG_VERSION");

    const AUDIO_IO_LAYOUTS: &'static [AudioIOLayout] = &[AudioIOLayout {
        main_input_channels: None,
        main_output_channels: NonZeroU32::new(2),
        ..AudioIOLayout::const_default()
    }];

    const MIDI_INPUT: MidiConfig = MidiConfig::Basic;
    const MIDI_OUTPUT: MidiConfig = MidiConfig::MidiCCs;
    const SAMPLE_ACCURATE_AUTOMATION: bool = true;

    type Editor = EguiEditor<ChordGlideUi>;
    type SysExMessage = ();
    type BackgroundTask = ();

    fn params(&self) -> Arc<dyn Params> {
        self.params.clone()
    }

    fn editor(&mut self, _async_executor: AsyncExecutor<Self>) -> Option<Self::Editor> {
        let state = EguiEditorState::from_size(
            Size::new(LogicalSize::new(560.0f64, 340.0f64)),
            1.0,
        );
        let settings = EguiNiceSettings::new().with_tile("ChordGlide").with_resize_hint(
            nice_plug::editor::ResizeHint {
                can_resize: true,
                can_resize_horizontally: true,
                can_resize_vertically: true,
                preserve_aspect_ratio: false,
                aspect_ratio_width: 1,
                aspect_ratio_height: 1,
                size_constraints: nice_plug::editor::SizeConstraints::logical(
                    Some(LogicalSize::new(420.0f32, 280.0f32)),
                    Some(LogicalSize::new(1600.0f32, 1200.0f32)),
                ),
            },
        );
        create_egui_editor(
            state,
            RepaintNotifier::default(),
            settings,
            ChordGlideUi {
                params: self.params.clone(),
                gui_ctx: None,
            },
        )
    }

    fn activate(
        &mut self,
        _audio_io_layout: &AudioIOLayout,
        buffer_config: &BufferConfig,
        _context: &mut impl ActivateContext<Self>,
    ) -> bool {
        self.sr = buffer_config.sample_rate;
        self.engine = cg_core::Engine::new(
            self.sr,
            self.params.bend_range.value(),
            self.params.glide_ms.value(),
            self.params.capture_ms.value(),
        );
        true
    }

    fn reset(&mut self) {
        self.engine = cg_core::Engine::new(
            self.sr,
            self.params.bend_range.value(),
            self.params.glide_ms.value(),
            self.params.capture_ms.value(),
        );
    }

    fn process(
        &mut self,
        buffer: &mut Buffer,
        _aux: &mut AuxiliaryBuffers,
        ctx: &mut impl ProcessContext<Self>,
    ) -> ProcessStatus {
        // MIDI 处理器不产生音频：必须把输出缓冲清零，否则宿主会读未初始化内容（实测爆电平 +20dB）
        for channel in buffer.as_slice() {
            channel.fill(0.0);
        }

        // keep engine params in sync (cheap)
        self.engine.set_params(
            self.params.bend_range.value(),
            self.params.glide_ms.value(),
            self.params.capture_ms.value(),
        );

        while let Some(ev) = ctx.next_event() {
            match ev {
                NoteEvent::NoteOn { key, velocity, .. } => {
                    if let Some(note) = key.number() {
                        self.engine.on_note_on(note, velocity);
                    }
                }
                NoteEvent::NoteOff { key, .. } => {
                    if let Some(note) = key.number() {
                        self.engine.on_note_off(note);
                    }
                }
                _ => {}
            }
        }

        let mut out = [cg_core::OutEvent::None; cg_core::MAX_OUT];
        let n = self.engine.process_block(buffer.samples() as u32, &mut out);
        let mut i = 0usize;
        while i < n {
            let e = match out[i] {
                cg_core::OutEvent::NoteOn {
                    channel,
                    note,
                    velocity,
                    timing,
                } => Some(NoteEvent::NoteOn {
                    timing,
                    voice_id: VoiceID::Wildcard,
                    channel: Channel::Number(channel.saturating_sub(1).min(15)),
                    key: Key::Number(note.min(127)),
                    velocity,
                }),
                cg_core::OutEvent::NoteOff {
                    channel,
                    note,
                    timing,
                } => Some(NoteEvent::NoteOff {
                    timing,
                    voice_id: VoiceID::Wildcard,
                    channel: Channel::Number(channel.saturating_sub(1).min(15)),
                    key: Key::Number(note.min(127)),
                    velocity: 0.0,
                }),
                cg_core::OutEvent::Pb {
                    channel,
                    value,
                    timing,
                } => Some(NoteEvent::MidiPitchBend {
                    timing,
                    channel: channel.saturating_sub(1).min(15),
                    value,
                }),
                cg_core::OutEvent::Cc {
                    channel,
                    cc,
                    value,
                    timing,
                } => Some(NoteEvent::MidiCC {
                    timing,
                    channel: channel.saturating_sub(1).min(15),
                    cc,
                    value,
                }),
                cg_core::OutEvent::None => None,
            };
            if let Some(event) = e {
                let _ = ctx.try_send_event(event);
            }
            i += 1;
        }

        ProcessStatus::Normal
    }
}

impl Vst3Plugin for ChordGlide {
    const VST3_CLASS_ID: [u8; 16] = *b"ChordGlideMVP001";
    const VST3_SUBCATEGORIES: &'static [Vst3SubCategory] =
        &[Vst3SubCategory::Instrument, Vst3SubCategory::Synth];
}

nice_plug::nice_export_vst3!(ChordGlide);
