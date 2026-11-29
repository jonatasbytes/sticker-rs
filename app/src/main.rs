#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use eframe::egui;
use figurinhas_core as core;
use image::imageops::FilterType;
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver};
use std::sync::Arc;
use std::time::Duration;

const PREVIEW: f32 = 420.0;
const THUMB: f32 = 64.0;

fn main() -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([860.0, 640.0])
            .with_min_inner_size([720.0, 560.0])
            .with_drag_and_drop(true),
        ..Default::default()
    };
    eframe::run_native(
        "Criador de Figurinhas",
        options,
        Box::new(|_cc| Ok(Box::<App>::default())),
    )
}

struct Item {
    name: String,
    clip: Arc<core::Clip>,
    framing: core::Framing,
    texture: Option<egui::TextureHandle>,
    /// Quadro desenhado na textura atual.
    frame: usize,
}

#[derive(Default)]
struct App {
    items: Vec<Item>,
    selected: usize,
    title: String,
    author: String,
    status: String,
    kind: core::Kind,
    /// Exportação em andamento, em outra thread.
    job: Option<Receiver<String>>,
    /// Conversão rápida: preencher o quadrado em vez de mostrar a imagem inteira.
    quick_fill: bool,
    /// Conversão rápida: GIFs viram figurinha parada.
    quick_static: bool,
    /// Conversão rápida: animadas saem em MP4.
    quick_mp4: bool,
}

impl App {
    fn add(&mut self, paths: Vec<PathBuf>) {
        let mut errors = Vec::new();
        for path in paths {
            if self.items.len() >= core::MAX_STICKERS {
                errors.push(format!("limite de {} figurinhas", core::MAX_STICKERS));
                break;
            }
            match core::load(&path) {
                Ok(clip) => {
                    let name = path
                        .file_name()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .into_owned();
                    self.items.push(Item {
                        name,
                        clip: Arc::new(clip),
                        framing: core::Framing::default(),
                        texture: None,
                        frame: 0,
                    });
                    self.selected = self.items.len() - 1;
                }
                Err(e) => errors.push(format!("{e:#}")),
            }
        }
        self.status = errors.join("; ");
    }

    fn refresh_textures(&mut self, ctx: &egui::Context) {
        let now = (ctx.input(|i| i.time) * 1000.0) as u64;
        for (index, item) in self.items.iter_mut().enumerate() {
            // Só a figurinha selecionada se mexe; as outras mostram o 1º quadro.
            let animate = self.kind == core::Kind::Animated
                && index == self.selected
                && item.clip.is_animated();
            let frame = if animate {
                ctx.request_repaint_after(Duration::from_millis(30));
                core::timeline::frame_at(&item.clip.delays, now)
            } else {
                0
            };
            if item.texture.is_some() && item.frame == frame {
                continue;
            }
            let img = core::render(&item.clip.frames[frame], item.framing, FilterType::Triangle);
            let size = [img.width() as usize, img.height() as usize];
            let color = egui::ColorImage::from_rgba_unmultiplied(size, img.as_raw());
            item.texture = Some(ctx.load_texture(&item.name, color, egui::TextureOptions::LINEAR));
            item.frame = frame;
        }
    }

    /// Cópia leve do que será exportado, para levar a outra thread.
    fn snapshot(&self) -> Vec<(Arc<core::Clip>, core::Framing)> {
        self.items
            .iter()
            .map(|i| (i.clip.clone(), i.framing))
            .collect()
    }

    fn start_job(
        &mut self,
        ctx: &egui::Context,
        work: impl FnOnce(&[core::Sticker]) -> String + Send + 'static,
    ) {
        let snapshot = self.snapshot();
        let (sender, receiver) = mpsc::channel();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let stickers: Vec<core::Sticker> = snapshot
                .iter()
                .map(|(clip, framing)| core::Sticker {
                    clip,
                    framing: *framing,
                })
                .collect();
            // Falha só se a janela já foi fechada.
            let _ = sender.send(work(&stickers));
            ctx.request_repaint();
        });
        self.job = Some(receiver);
        self.status = "Exportando...".into();
    }

    fn poll_job(&mut self) {
        let Some(job) = &self.job else {
            return;
        };
        match job.try_recv() {
            Ok(message) => self.status = message,
            Err(mpsc::TryRecvError::Empty) => return,
            Err(mpsc::TryRecvError::Disconnected) => {
                self.status = "Erro: a exportação foi interrompida".into();
            }
        }
        self.job = None;
    }

    fn save_pack(&mut self, ctx: &egui::Context) {
        let Some(path) = rfd::FileDialog::new()
            .add_filter("Pack de figurinhas", &["wastickers"])
            .set_file_name("pack.wastickers")
            .save_file()
        else {
            return;
        };
        let (title, author, kind) = (self.title.clone(), self.author.clone(), self.kind);
        self.start_job(ctx, move |stickers| {
            match core::export_wastickers(&path, &title, &author, kind, stickers) {
                Ok(()) => format!("Pack salvo em {}", path.display()),
                Err(e) => format!("Erro: {e:#}"),
            }
        });
    }

    fn save_webp(&mut self, ctx: &egui::Context) {
        let Some(dir) = rfd::FileDialog::new().pick_folder() else {
            return;
        };
        let kind = self.kind;
        self.start_job(ctx, move |stickers| {
            match core::export_webp(&dir, kind, stickers) {
                Ok(paths) => format!("{} arquivo(s) salvos em {}", paths.len(), dir.display()),
                Err(e) => format!("Erro: {e:#}"),
            }
        });
    }

    /// Converte arquivos direto para .webp no tamanho do WhatsApp, sem editar.
    /// GIF e WebP animado viram figurinha animada; o resto, estática.
    fn quick_convert(&mut self, ctx: &egui::Context) {
        let Some(files) = rfd::FileDialog::new()
            .set_title("Escolha as imagens ou GIFs")
            .add_filter("Imagens", &["png", "jpg", "jpeg", "webp", "gif", "bmp"])
            .pick_files()
        else {
            return;
        };
        let Some(dir) = rfd::FileDialog::new()
            .set_title("Pasta onde salvar as figurinhas")
            .pick_folder()
        else {
            return;
        };
        let options = core::ConvertOptions {
            mode: if self.quick_fill {
                core::Mode::Fill
            } else {
                core::Mode::Fit
            },
            force_static: self.quick_static,
            mp4: self.quick_mp4,
        };
        let (sender, receiver) = mpsc::channel();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let mut done = 0;
            let mut errors = Vec::new();
            for file in &files {
                match core::convert_file(file, &dir, options) {
                    Ok(_) => done += 1,
                    Err(e) => {
                        let name = file.file_name().unwrap_or_default().to_string_lossy();
                        errors.push(format!("{name}: {e:#}"));
                    }
                }
            }
            let mut message = format!("{done} figurinha(s) salvas em {}", dir.display());
            if !errors.is_empty() {
                message.push_str(&format!(" | Erros: {}", errors.join("; ")));
            }
            let _ = sender.send(message);
            ctx.request_repaint();
        });
        self.job = Some(receiver);
        self.status = "Convertendo...".into();
    }

    fn save_mp4(&mut self, ctx: &egui::Context) {
        let Some(dir) = rfd::FileDialog::new().pick_folder() else {
            return;
        };
        self.start_job(ctx, move |stickers| {
            match core::export_mp4(&dir, stickers) {
                Ok(paths) => format!("{} MP4(s) salvos em {}", paths.len(), dir.display()),
                Err(e) => format!("Erro: {e:#}"),
            }
        });
    }

    fn kind_bar(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.label("Tipo:");
            let before = self.kind;
            ui.selectable_value(&mut self.kind, core::Kind::Static, "Estáticas");
            ui.selectable_value(&mut self.kind, core::Kind::Animated, "Animadas");
            if self.kind != before {
                self.status.clear();
                ui.ctx().request_repaint();
            }
            ui.weak(match self.kind {
                core::Kind::Static => "Em GIFs, usa só o primeiro quadro",
                core::Kind::Animated => "GIF ou WebP animado, até 10 s e 500 KB",
            });
        });
    }

    /// Itens que não servem para o tipo escolhido.
    fn still_in_animated(&self) -> usize {
        if self.kind == core::Kind::Static {
            return 0;
        }
        self.items.iter().filter(|i| !i.clip.is_animated()).count()
    }

    fn list(&mut self, ui: &mut egui::Ui) {
        if ui.button("➕ Adicionar imagens").clicked() {
            if let Some(paths) = rfd::FileDialog::new()
                .add_filter("Imagens", &["png", "jpg", "jpeg", "webp", "gif", "bmp"])
                .pick_files()
            {
                self.add(paths);
            }
        }
        ui.label(format!("{}/{}", self.items.len(), core::MAX_STICKERS));
        egui::ScrollArea::vertical().show(ui, |ui| {
            for (i, item) in self.items.iter().enumerate() {
                ui.horizontal(|ui| {
                    if let Some(texture) = &item.texture {
                        let image = egui::Image::new(texture)
                            .fit_to_exact_size(egui::vec2(THUMB, THUMB))
                            .sense(egui::Sense::click());
                        if ui.add(image).clicked() {
                            self.selected = i;
                        }
                    }
                    let still = self.kind == core::Kind::Animated && !item.clip.is_animated();
                    let label = if still {
                        format!("⚠ {} (sem movimento)", item.name)
                    } else {
                        item.name.clone()
                    };
                    if ui.selectable_label(self.selected == i, label).clicked() {
                        self.selected = i;
                    }
                });
            }
        });
    }

    fn editor(&mut self, ui: &mut egui::Ui) {
        let Some(item) = self.items.get_mut(self.selected) else {
            ui.centered_and_justified(|ui| {
                ui.heading("Arraste imagens para cá");
            });
            return;
        };
        let before = item.framing;
        let mut remove = false;

        ui.horizontal(|ui| {
            ui.selectable_value(&mut item.framing.mode, core::Mode::Fit, "Imagem inteira");
            ui.selectable_value(&mut item.framing.mode, core::Mode::Fill, "Preencher");
            ui.add(egui::Slider::new(&mut item.framing.zoom, 0.2..=5.0).text("zoom"));
        });
        ui.horizontal(|ui| {
            if ui.button("Centralizar").clicked() {
                item.framing = core::Framing {
                    mode: item.framing.mode,
                    ..Default::default()
                };
            }
            remove = ui.button("🗑 Remover").clicked();
            ui.weak("Arraste para mover, role para dar zoom");
        });

        let side = PREVIEW.min(ui.available_width()).min(ui.available_height());
        let (rect, response) = ui.allocate_exact_size(egui::vec2(side, side), egui::Sense::drag());
        checkerboard(ui.painter(), rect);
        if let Some(texture) = &item.texture {
            let uv = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));
            ui.painter()
                .image(texture.id(), rect, uv, egui::Color32::WHITE);
        }

        let delta = response.drag_delta() / side;
        item.framing.offset_x = (item.framing.offset_x + delta.x).clamp(-2.0, 2.0);
        item.framing.offset_y = (item.framing.offset_y + delta.y).clamp(-2.0, 2.0);
        if response.hovered() {
            let scroll = ui.input(|i| i.smooth_scroll_delta.y);
            item.framing.zoom = (item.framing.zoom * (scroll * 0.002).exp()).clamp(0.2, 5.0);
        }

        if item.framing != before {
            item.texture = None;
            ui.ctx().request_repaint();
        }
        if remove {
            self.items.remove(self.selected);
            self.selected = self.selected.min(self.items.len().saturating_sub(1));
        }
    }

    fn export_bar(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.label("Pack:");
            ui.add(egui::TextEdit::singleline(&mut self.title).desired_width(180.0));
            ui.label("Autor:");
            ui.add(egui::TextEdit::singleline(&mut self.author).desired_width(140.0));
        });
        let still = self.still_in_animated();
        if still > 0 {
            ui.colored_label(
                ui.visuals().warn_fg_color,
                format!("Remova {still} imagem(ns) sem movimento ou volte para Estáticas"),
            );
        }
        ui.horizontal(|ui| {
            let idle = self.job.is_none();
            let usable = idle && still == 0;
            let ready = usable
                && self.items.len() >= core::MIN_STICKERS
                && !self.title.trim().is_empty()
                && !self.author.trim().is_empty();
            if ui
                .add_enabled(ready, egui::Button::new("📦 Exportar .wastickers"))
                .on_disabled_hover_text("Precisa de nome, autor e pelo menos 3 figurinhas válidas")
                .clicked()
            {
                self.save_pack(ui.ctx());
            }
            let can_save = usable && !self.items.is_empty();
            if ui
                .add_enabled(can_save, egui::Button::new("🖼 Salvar .webp"))
                .clicked()
            {
                self.save_webp(ui.ctx());
            }
            let can_mp4 = usable && self.kind == core::Kind::Animated && !self.items.is_empty();
            if ui
                .add_enabled(can_mp4, egui::Button::new("🎬 Salvar .mp4"))
                .on_hover_text(
                    "512x512, até 10 s, para apps que só importam MP4 (precisa do ffmpeg)",
                )
                .on_disabled_hover_text("Disponível no modo Animadas")
                .clicked()
            {
                self.save_mp4(ui.ctx());
            }
            if !idle {
                ui.spinner();
            }
        });
        ui.horizontal(|ui| {
            let idle = self.job.is_none();
            if ui
                .add_enabled(idle, egui::Button::new("⚡ Converter arquivos direto"))
                .on_hover_text(
                    "Escolhe imagens/GIFs e salva .webp 512x512 prontos (até 100 KB; animadas até 500 KB e 10 s)",
                )
                .clicked()
            {
                self.quick_convert(ui.ctx());
            }
            ui.checkbox(&mut self.quick_fill, "Preencher");
            ui.checkbox(&mut self.quick_static, "GIF como imagem parada");
            ui.checkbox(&mut self.quick_mp4, "Animadas em MP4")
                .on_hover_text("Para apps que só importam vídeo (precisa do ffmpeg)");
        });
        ui.label(&self.status);
    }
}

fn checkerboard(painter: &egui::Painter, rect: egui::Rect) {
    const CELLS: usize = 16;
    let cell = rect.width() / CELLS as f32;
    for y in 0..CELLS {
        for x in 0..CELLS {
            let gray = if (x + y) % 2 == 0 { 200 } else { 160 };
            let min = rect.min + egui::vec2(x as f32 * cell, y as f32 * cell);
            painter.rect_filled(
                egui::Rect::from_min_size(min, egui::vec2(cell, cell)),
                0.0,
                egui::Color32::from_gray(gray),
            );
        }
    }
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        let dropped: Vec<PathBuf> = ctx.input(|i| {
            i.raw
                .dropped_files
                .iter()
                .filter_map(|f| f.path.clone())
                .collect()
        });
        if !dropped.is_empty() {
            self.add(dropped);
        }
        self.poll_job();
        self.refresh_textures(ctx);

        egui::TopBottomPanel::top("kind").show(ctx, |ui| self.kind_bar(ui));

        egui::TopBottomPanel::bottom("export").show(ctx, |ui| self.export_bar(ui));
        egui::SidePanel::left("list")
            .default_width(220.0)
            .show(ctx, |ui| self.list(ui));
        egui::CentralPanel::default().show(ctx, |ui| self.editor(ui));
    }
}
