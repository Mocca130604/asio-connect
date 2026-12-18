//! SoundLink ASIO — Clean Minimalist Native Rust Mixer & Router (`egui` / `eframe`).

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;

use eframe::egui::{
    self, Align, Color32, FontId, Frame, Layout, Margin, Rect, RichText, Rounding, Sense, Stroke,
    Vec2,
};
use soundlink_capture::{CaptureEngine, CaptureSource};
use soundlink_core::{
    db_to_linear, linear_to_db, ChannelId, RouteMask, RoutingPreset, SharedMemoryHandle,
};

const BG_CANVAS: Color32 = Color32::from_rgb(0x11, 0x11, 0x13);
const BG_TOPBAR: Color32 = Color32::from_rgb(0x14, 0x14, 0x17);
const BG_CARD: Color32 = Color32::from_rgb(0x16, 0x16, 0x19);
const BG_MASTER: Color32 = Color32::from_rgb(0x19, 0x19, 0x1D);
const BG_WELL: Color32 = Color32::from_rgb(0x0C, 0x0C, 0x0E);
const BORDER_SUBTLE: Color32 = Color32::from_rgb(0x23, 0x23, 0x27);
const BORDER_STRONG: Color32 = Color32::from_rgb(0x32, 0x32, 0x38);
const TEXT_PRIMARY: Color32 = Color32::from_rgb(0xF4, 0xF4, 0xF5);
const TEXT_SUB: Color32 = Color32::from_rgb(0xA1, 0xA1, 0xAA);
const TEXT_MUTED: Color32 = Color32::from_rgb(0x71, 0x71, 0x7A);
const ACCENT_ORANGE: Color32 = Color32::from_rgb(0xF9, 0x73, 0x16);
const SIGNAL_GREEN: Color32 = Color32::from_rgb(0x22, 0xC5, 0x5E);
const MUTE_BG: Color32 = Color32::from_rgb(0x27, 0x14, 0x16);
const MUTE_BORDER: Color32 = Color32::from_rgb(0x7F, 0x1D, 0x1D);
const MUTE_TEXT: Color32 = Color32::from_rgb(0xFC, 0xA5, 0xA5);

fn main() -> eframe::Result<()> {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1020.0, 600.0])
            .with_min_inner_size([860.0, 520.0])
            .with_title("SoundLink ASIO"),
        ..Default::default()
    };

    eframe::run_native(
        "SoundLink ASIO",
        options,
        Box::new(|cc| Ok(Box::new(SoundLinkApp::new(cc)))),
    )
}

struct SoundLinkApp {
    shm: Arc<SharedMemoryHandle>,
    capture: Option<CaptureEngine>,
    capture_source: CaptureSource,
    active_preset: RoutingPreset,
    smoothed_peaks: [(f32, f32); 4],
}

impl SoundLinkApp {
    fn new(cc: &eframe::CreationContext<'_>) -> Self {
        apply_minimal_theme(&cc.egui_ctx);

        let shm = Arc::new(
            SharedMemoryHandle::open_or_create()
                .unwrap_or_else(|_| SharedMemoryHandle::new_local()),
        );
        let capture_source = CaptureSource::AllPcAuto;
        let capture = Some(CaptureEngine::start(capture_source, Arc::clone(&shm)));

        Self {
            shm,
            capture,
            capture_source,
            active_preset: RoutingPreset::GuitarAndYouTube,
            smoothed_peaks: [(0.0, 0.0); 4],
        }
    }

    fn restart_capture(&mut self, new_source: CaptureSource) {
        self.capture_source = new_source;
        if let Some(mut old) = self.capture.take() {
            old.stop();
        }
        self.capture = Some(CaptureEngine::start(new_source, Arc::clone(&self.shm)));
    }

    fn update_smoothed_peaks(&mut self) {
        let ctrl = &self.shm.block().control;
        let ids = [
            ChannelId::GuitarDaw,
            ChannelId::PcAudio,
            ChannelId::StreamMix,
            ChannelId::Master,
        ];
        for (i, ch) in ids.iter().enumerate() {
            let (raw_l, raw_r) = ctrl.peak(*ch);
            let decay = 0.84;
            self.smoothed_peaks[i].0 = (self.smoothed_peaks[i].0 * decay).max(raw_l.min(1.0));
            self.smoothed_peaks[i].1 = (self.smoothed_peaks[i].1 * decay).max(raw_r.min(1.0));
        }
    }
}

impl eframe::App for SoundLinkApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.update_smoothed_peaks();
        ctx.request_repaint_after(Duration::from_millis(20));

        // Top Bar
        egui::TopBottomPanel::top("topbar")
            .frame(
                Frame::none()
                    .fill(BG_TOPBAR)
                    .inner_margin(Margin::symmetric(18.0, 11.0))
                    .stroke(Stroke::new(1.0, BORDER_SUBTLE)),
            )
            .show(ctx, |ui| {
                self.render_topbar(ui);
            });

        // Bottom Status Bar
        egui::TopBottomPanel::bottom("statusbar")
            .frame(
                Frame::none()
                    .fill(BG_TOPBAR)
                    .inner_margin(Margin::symmetric(18.0, 7.0))
                    .stroke(Stroke::new(1.0, BORDER_SUBTLE)),
            )
            .show(ctx, |ui| {
                self.render_statusbar(ui);
            });

        // Right Routing & Engine Panel
        egui::SidePanel::right("right_panel")
            .resizable(false)
            .exact_width(340.0)
            .frame(
                Frame::none()
                    .fill(BG_CANVAS)
                    .inner_margin(Margin::same(18.0))
                    .stroke(Stroke::new(1.0, BORDER_SUBTLE)),
            )
            .show(ctx, |ui| {
                self.render_right_panel(ui);
            });

        // Left/Center Studio Mixer
        egui::CentralPanel::default()
            .frame(Frame::none().fill(BG_CANVAS).inner_margin(Margin::same(18.0)))
            .show(ctx, |ui| {
                self.render_mixer(ui);
            });
    }
}

impl SoundLinkApp {
    fn render_topbar(&mut self, ui: &mut egui::Ui) {
        let ctrl = &self.shm.block().control;
        let sr = ctrl.sample_rate.load(Ordering::Relaxed);
        let bs = ctrl.buffer_size.load(Ordering::Relaxed);
        let lat = ctrl.latency_ms();
        let active = ctrl.driver_active.load(Ordering::Relaxed);

        ui.horizontal(|ui| {
            // Brand
            let (dot_rect, _) = ui.allocate_exact_size(Vec2::splat(8.0), Sense::hover());
            ui.painter()
                .circle_filled(dot_rect.center(), 3.5, TEXT_PRIMARY);
            ui.label(
                RichText::new("SoundLink")
                    .size(14.0)
                    .strong()
                    .color(TEXT_PRIMARY),
            );
            ui.label(RichText::new("ASIO").size(12.0).color(TEXT_MUTED));

            ui.add_space(10.0);
            ui.separator();
            ui.add_space(8.0);

            // Live hardware telemetry
            let (hw_dot, _) = ui.allocate_exact_size(Vec2::splat(8.0), Sense::hover());
            ui.painter().circle_filled(
                hw_dot.center(),
                3.5,
                if active { SIGNAL_GREEN } else { TEXT_MUTED },
            );
            ui.label(
                RichText::new(if active {
                    "ASIO Active"
                } else {
                    "Standby (Open DAW)"
                })
                .size(12.0)
                .color(if active { TEXT_PRIMARY } else { TEXT_SUB }),
            );
            ui.label(RichText::new("/").color(BORDER_STRONG));
            ui.label(
                RichText::new(format!("{:.1} kHz", sr as f32 / 1000.0))
                    .monospace()
                    .size(11.5)
                    .color(TEXT_SUB),
            );
            ui.label(RichText::new("/").color(BORDER_STRONG));
            ui.label(
                RichText::new(format!("{bs} smp"))
                    .monospace()
                    .size(11.5)
                    .color(TEXT_SUB),
            );
            ui.label(RichText::new("/").color(BORDER_STRONG));
            ui.label(
                RichText::new(format!("{lat:.1} ms"))
                    .monospace()
                    .strong()
                    .size(11.5)
                    .color(TEXT_PRIMARY),
            );

            // Right-aligned Segmented Presets
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                Frame::none()
                    .fill(BG_WELL)
                    .stroke(Stroke::new(1.0, BORDER_SUBTLE))
                    .rounding(Rounding::same(6.0))
                    .inner_margin(Margin::same(2.0))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 2.0;
                            self.preset_tab(ui, "Stream", RoutingPreset::LiveStream);
                            self.preset_tab(ui, "Record", RoutingPreset::RecordOnly);
                            self.preset_tab(ui, "Guitar + YT", RoutingPreset::GuitarAndYouTube);
                        });
                    });
            });
        });
    }

    fn preset_tab(&mut self, ui: &mut egui::Ui, label: &str, preset: RoutingPreset) {
        let selected = self.active_preset == preset;
        let btn = egui::Button::new(
            RichText::new(label)
                .size(11.5)
                .color(if selected { TEXT_PRIMARY } else { TEXT_MUTED }),
        )
        .fill(if selected {
            Color32::from_rgb(0x27, 0x27, 0x2A)
        } else {
            Color32::TRANSPARENT
        })
        .stroke(Stroke::NONE)
        .rounding(Rounding::same(4.0))
        .min_size(Vec2::new(66.0, 22.0));

        if ui.add(btn).clicked() {
            self.active_preset = preset;
            self.shm.block().control.apply_preset(preset);
        }
    }

    fn render_statusbar(&self, ui: &mut egui::Ui) {
        let ctrl = &self.shm.block().control;
        let cap_active = ctrl.capture_active.load(Ordering::Relaxed);
        let dev_name = self
            .capture
            .as_ref()
            .map(|c| c.active_device_name())
            .unwrap_or_else(|| "Stopped".into());

        ui.horizontal(|ui| {
            ui.label(
                RichText::new(format!("PC Audio: {dev_name}"))
                    .size(11.0)
                    .color(TEXT_MUTED),
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.label(
                    RichText::new(if cap_active {
                        "IPC Connected · User-Mode"
                    } else {
                        "Capture Idle · User-Mode"
                    })
                    .monospace()
                    .size(11.0)
                    .color(TEXT_MUTED),
                );
            });
        });
    }

    fn render_mixer(&mut self, ui: &mut egui::Ui) {
        ui.label(
            RichText::new("MIXER")
                .size(10.5)
                .strong()
                .color(TEXT_MUTED),
        );
        ui.add_space(10.0);

        let avail = ui.available_size();
        let strip_gap = 10.0;
        let strip_w = ((avail.x - strip_gap * 3.0) / 4.0).max(120.0);
        let strip_h = (avail.y - 4.0).max(360.0);

        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = strip_gap;
            self.render_channel_strip(
                ui,
                ChannelId::GuitarDaw,
                "Guitar / DAW",
                "ASIO In 1-2",
                false,
                strip_w,
                strip_h,
            );
            self.render_channel_strip(
                ui,
                ChannelId::PcAudio,
                "PC Audio",
                "All System",
                false,
                strip_w,
                strip_h,
            );
            self.render_channel_strip(
                ui,
                ChannelId::StreamMix,
                "Stream Mix",
                "OBS / Discord",
                false,
                strip_w,
                strip_h,
            );
            self.render_channel_strip(
                ui,
                ChannelId::Master,
                "Master",
                "MK3 Out 1-2",
                true,
                strip_w,
                strip_h,
            );
        });
    }

    #[allow(clippy::too_many_arguments)]
    fn render_channel_strip(
        &mut self,
        ui: &mut egui::Ui,
        ch: ChannelId,
        title: &str,
        subtitle: &str,
        is_master: bool,
        width: f32,
        height: f32,
    ) {
        let ctrl = &self.shm.block().control;
        let idx = ch as usize;
        let (pk_l, pk_r) = self.smoothed_peaks[idx];

        let max_db = if ch == ChannelId::PcAudio { 18.0 } else { 6.0 };
        let mut gain_db = linear_to_db(ctrl.gain(ch)).clamp(-60.0, max_db);
        let muted = ctrl.is_muted(ch);
        let solo = ctrl.is_solo(ch);
        let limiter_on = ctrl.limiter_enabled.load(Ordering::Relaxed);

        Frame::none()
            .fill(if is_master { BG_MASTER } else { BG_CARD })
            .stroke(Stroke::new(
                1.0,
                if is_master {
                    BORDER_STRONG
                } else {
                    BORDER_SUBTLE
                },
            ))
            .rounding(Rounding::same(8.0))
            .inner_margin(Margin::same(12.0))
            .show(ui, |ui| {
                ui.set_width(width - 24.0);
                ui.set_height(height - 24.0);

                ui.vertical(|ui| {
                    ui.label(RichText::new(title).size(12.5).strong().color(TEXT_PRIMARY));
                    ui.label(RichText::new(subtitle).size(10.5).color(TEXT_MUTED));
                    ui.add_space(6.0);
                    ui.separator();
                    ui.add_space(10.0);

                    // Stereo Meter + Vertical Fader
                    let meter_h = (height - 195.0).max(150.0);
                    ui.horizontal(|ui| {
                        let inner_w = ui.available_width();
                        let pad = ((inner_w - 64.0) * 0.5).max(4.0);
                        ui.add_space(pad);

                        // Left & Right thin VU meters
                        draw_vu_bar(ui, pk_l, meter_h, is_master);
                        ui.add_space(3.0);
                        draw_vu_bar(ui, pk_r, meter_h, is_master);
                        ui.add_space(16.0);

                        // Minimal Vertical Slider
                        ui.spacing_mut().slider_width = meter_h;
                        let slider = egui::Slider::new(&mut gain_db, -60.0..=max_db)
                            .vertical()
                            .show_value(false);
                        if ui.add(slider).changed() {
                            let lin = if gain_db <= -59.5 {
                                0.0
                            } else {
                                db_to_linear(gain_db)
                            };
                            ctrl.set_gain(ch, lin);
                        }
                    });

                    ui.add_space(12.0);
                    let db_label = if gain_db <= -59.5 {
                        "-inf dB".to_string()
                    } else {
                        format!("{:+.1} dB", gain_db)
                    };
                    ui.with_layout(Layout::top_down(Align::Center), |ui| {
                        ui.label(
                            RichText::new(db_label)
                                .monospace()
                                .size(12.0)
                                .color(if muted { TEXT_MUTED } else { TEXT_PRIMARY }),
                        );
                    });

                    ui.add_space(10.0);

                    if is_master {
                        let btn = egui::Button::new(
                            RichText::new(if limiter_on {
                                "Limiter: On"
                            } else {
                                "Limiter: Off"
                            })
                            .size(11.0)
                            .color(if limiter_on { TEXT_PRIMARY } else { TEXT_MUTED }),
                        )
                        .fill(Color32::from_rgb(0x1E, 0x1E, 0x22))
                        .stroke(Stroke::new(1.0, BORDER_STRONG))
                        .rounding(Rounding::same(5.0))
                        .min_size(Vec2::new(ui.available_width(), 26.0));
                        if ui.add(btn).clicked() {
                            ctrl.limiter_enabled.store(!limiter_on, Ordering::Relaxed);
                        }
                    } else {
                        let half = (ui.available_width() - 6.0) * 0.5;
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 6.0;
                            let m_btn = egui::Button::new(
                                RichText::new("M")
                                    .size(11.0)
                                    .color(if muted { MUTE_TEXT } else { TEXT_SUB }),
                            )
                            .fill(if muted {
                                MUTE_BG
                            } else {
                                Color32::from_rgb(0x1E, 0x1E, 0x22)
                            })
                            .stroke(Stroke::new(
                                1.0,
                                if muted { MUTE_BORDER } else { BORDER_STRONG },
                            ))
                            .rounding(Rounding::same(5.0))
                            .min_size(Vec2::new(half, 26.0));
                            if ui.add(m_btn).clicked() {
                                ctrl.set_muted(ch, !muted);
                            }

                            let s_btn = egui::Button::new(
                                RichText::new("S").size(11.0).color(if solo {
                                    Color32::from_rgb(0xFD, 0xBA, 0x74)
                                } else {
                                    TEXT_SUB
                                }),
                            )
                            .fill(if solo {
                                Color32::from_rgb(0x29, 0x1C, 0x11)
                            } else {
                                Color32::from_rgb(0x1E, 0x1E, 0x22)
                            })
                            .stroke(Stroke::new(
                                1.0,
                                if solo {
                                    Color32::from_rgb(0x9A, 0x34, 0x12)
                                } else {
                                    BORDER_STRONG
                                },
                            ))
                            .rounding(Rounding::same(5.0))
                            .min_size(Vec2::new(half, 26.0));
                            if ui.add(s_btn).clicked() {
                                ctrl.set_solo(ch, !solo);
                            }
                        });
                    }
                });
            });
    }

    fn render_right_panel(&mut self, ui: &mut egui::Ui) {
        ui.label(
            RichText::new("ROUTING MATRIX")
                .size(10.5)
                .strong()
                .color(TEXT_MUTED),
        );
        ui.add_space(10.0);

        // 3x3 Routing Matrix Card
        Frame::none()
            .fill(BG_CARD)
            .stroke(Stroke::new(1.0, BORDER_SUBTLE))
            .rounding(Rounding::same(8.0))
            .inner_margin(Margin::same(14.0))
            .show(ui, |ui| {
                egui::Grid::new("routing_grid")
                    .num_columns(4)
                    .spacing([12.0, 12.0])
                    .min_col_width(48.0)
                    .show(ui, |ui| {
                        ui.label(RichText::new("SOURCE").size(10.0).strong().color(TEXT_MUTED));
                        ui.label(RichText::new("DAW").size(10.0).strong().color(TEXT_MUTED));
                        ui.label(RichText::new("PHONES").size(10.0).strong().color(TEXT_MUTED));
                        ui.label(RichText::new("STREAM").size(10.0).strong().color(TEXT_MUTED));
                        ui.end_row();

                        self.route_row(
                            ui,
                            "Guitar In 1",
                            "MK3 Input",
                            Some(RouteMask::GUITAR_TO_DAW),
                            Some(RouteMask::GUITAR_TO_PHONES),
                            Some(RouteMask::GUITAR_TO_STREAM),
                        );
                        self.route_row(
                            ui,
                            "DAW / Amp Sim",
                            "ASIO Client",
                            None,
                            Some(RouteMask::DAW_TO_PHONES),
                            Some(RouteMask::DAW_TO_STREAM),
                        );
                        self.route_row(
                            ui,
                            "PC Audio",
                            "All System",
                            Some(RouteMask::PC_TO_DAW),
                            Some(RouteMask::PC_TO_PHONES),
                            Some(RouteMask::PC_TO_STREAM),
                        );
                    });
            });

        ui.add_space(18.0);
        ui.label(
            RichText::new("ENGINE")
                .size(10.5)
                .strong()
                .color(TEXT_MUTED),
        );
        ui.add_space(10.0);

        Frame::none()
            .fill(BG_CARD)
            .stroke(Stroke::new(1.0, BORDER_SUBTLE))
            .rounding(Rounding::same(8.0))
            .inner_margin(Margin::same(14.0))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new("PC Audio Source").size(11.5).color(TEXT_SUB));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let mut selected = self.capture_source;
                        egui::ComboBox::from_id_salt("pc_audio_src")
                            .selected_text(selected.label())
                            .width(170.0)
                            .show_ui(ui, |ui| {
                                ui.selectable_value(
                                    &mut selected,
                                    CaptureSource::AllPcAuto,
                                    CaptureSource::AllPcAuto.label(),
                                );
                                ui.selectable_value(
                                    &mut selected,
                                    CaptureSource::VbCable,
                                    CaptureSource::VbCable.label(),
                                );
                                ui.selectable_value(
                                    &mut selected,
                                    CaptureSource::SystemLoopback,
                                    CaptureSource::SystemLoopback.label(),
                                );
                            });
                        if selected != self.capture_source {
                            self.restart_capture(selected);
                        }
                    });
                });

                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    ui.label(RichText::new("ASIO Backend").size(11.5).color(TEXT_SUB));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.label(RichText::new("ASIO4ALL v2").size(11.5).color(TEXT_PRIMARY));
                    });
                });

                if let Some(err) = self.capture.as_ref().and_then(|c| c.last_error()) {
                    ui.add_space(8.0);
                    ui.label(RichText::new(err).size(10.5).color(MUTE_TEXT));
                }

                ui.add_space(10.0);
                ui.separator();
                ui.add_space(8.0);

                let block = self.shm.block();
                let xruns = block.control.xruns.load(Ordering::Relaxed);
                let ring_fill = block.pc_to_asio.available_read();
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(format!("XRuns: {xruns}"))
                            .monospace()
                            .size(11.0)
                            .color(TEXT_SUB),
                    );
                    ui.add_space(12.0);
                    ui.label(
                        RichText::new(format!("Ring: {ring_fill} smp"))
                            .monospace()
                            .size(11.0)
                            .color(TEXT_SUB),
                    );
                });
            });
    }

    fn route_row(
        &mut self,
        ui: &mut egui::Ui,
        name: &str,
        sub: &str,
        daw: Option<u32>,
        phones: Option<u32>,
        stream: Option<u32>,
    ) {
        ui.vertical(|ui| {
            ui.label(RichText::new(name).size(12.0).color(TEXT_PRIMARY));
            ui.label(RichText::new(sub).size(10.0).color(TEXT_MUTED));
        });
        for flag in [daw, phones, stream] {
            match flag {
                Some(bit) => {
                    let ctrl = &self.shm.block().control;
                    let on = ctrl.route_enabled(bit);
                    let btn = egui::Button::new(
                        RichText::new(if on { "✓" } else { "" })
                            .strong()
                            .size(12.0)
                            .color(BG_CANVAS),
                    )
                    .fill(if on { ACCENT_ORANGE } else { BG_CANVAS })
                    .stroke(Stroke::new(
                        1.0,
                        if on { ACCENT_ORANGE } else { BORDER_STRONG },
                    ))
                    .rounding(Rounding::same(5.0))
                    .min_size(Vec2::splat(26.0));
                    if ui.add(btn).clicked() {
                        ctrl.set_route(bit, !on);
                    }
                }
                None => {
                    ui.label(RichText::new("—").color(BORDER_STRONG));
                }
            }
        }
        ui.end_row();
    }
}

fn draw_vu_bar(ui: &mut egui::Ui, level: f32, height: f32, is_master: bool) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(5.0, height), Sense::hover());
    let p = ui.painter();
    p.rect_filled(rect, Rounding::same(2.5), BG_WELL);

    let clamped = level.clamp(0.0, 1.0);
    let fill_h = (height * clamped).max(2.0);
    let fill_rect = Rect::from_min_max(
        egui::pos2(rect.min.x, rect.max.y - fill_h),
        rect.max,
    );
    let color = if clamped > 0.94 {
        Color32::from_rgb(0xEF, 0x44, 0x44)
    } else if is_master {
        SIGNAL_GREEN
    } else {
        Color32::from_rgb(0xD4, 0xD4, 0xD8)
    };
    p.rect_filled(fill_rect, Rounding::same(2.5), color);
}

fn apply_minimal_theme(ctx: &egui::Context) {
    let mut visuals = egui::Visuals::dark();
    visuals.panel_fill = BG_CANVAS;
    visuals.window_fill = BG_CARD;
    visuals.extreme_bg_color = BG_WELL;
    visuals.selection.bg_fill = ACCENT_ORANGE;
    visuals.selection.stroke = Stroke::new(1.0, ACCENT_ORANGE);
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0, BORDER_SUBTLE);
    visuals.widgets.inactive.bg_fill = Color32::from_rgb(0x27, 0x27, 0x2A);
    visuals.widgets.hovered.bg_fill = Color32::from_rgb(0x32, 0x32, 0x38);
    visuals.widgets.active.bg_fill = ACCENT_ORANGE;
    ctx.set_visuals(visuals);

    let mut style = (*ctx.style()).clone();
    style.text_styles.insert(
        egui::TextStyle::Body,
        FontId::new(12.0, egui::FontFamily::Proportional),
    );
    ctx.set_style(style);
}
