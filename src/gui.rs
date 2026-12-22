use crate::cli::parse_num;
use crate::container::SaveFile;
use crate::games::Game;
use crate::additem;
use crate::reinforce;
use crate::world;
use crate::extras;
use crate::ds1char::{self, Character};
use crate::ds1world::{self, Anchors};
use crate::inventory::{self, Table};
use crate::items::{db, Cat};
use crate::scan::{find_utf16, find_values, fixed_blocks, read_uint, scan_stats, write_uint, Cluster, FixedBlock, StatBlock};
use eframe::egui;

pub fn run(file: Option<std::path::PathBuf>) -> anyhow::Result<()> {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default().with_inner_size([1100.0, 740.0]).with_title("SoulSave"),
        ..Default::default()
    };
    eframe::run_native("SoulSave", options, Box::new(move |_cc| {
        let mut app = App::default();
        if let Some(p) = file {
            app.load_path(&p);
        }
        Ok(Box::new(app))
    }))
        .map_err(|e| anyhow::anyhow!("{e}"))
}

#[derive(PartialEq, Clone, Copy)]
enum Tab {
    Character,
    Inventory,
    World,
    Finder,
    Hex,
    Tools,
    Info,
}

struct App {
    save: Option<SaveFile>,
    game: Game,
    tab: Tab,
    status: String,
    blocks: Vec<StatBlock>,
    fixed: Vec<FixedBlock>,
    tables: Vec<Table>,
    table: usize,
    inv_filter: String,
    inv_slot: Option<usize>,
    swap_query: String,
    add_query: String,
    add_qty: u32,
    add_pick: Option<(Cat, u32)>,
    add_inf: u32,
    add_lvl: u32,
    re_for: Option<(usize, u32)>,
    re_inf: u32,
    re_lvl: u32,
    worlds: Vec<world::World>,
    world_sel: usize,
    world_filter: String,
    selected: usize,
    keep_level: bool,
    name_query: String,
    name_hits: Vec<usize>,
    find_input: String,
    find_width: usize,
    find_window: u32,
    find_results: Vec<Cluster>,
    find_values: Vec<u32>,
    edit_offset: String,
    edit_width: usize,
    edit_value: u32,
    hex_offset: String,
    ds1_for: Option<usize>,
    ds1_name: String,
    ds1_hours: u32,
    ds1_mins: u32,
    ds1_estus: (u32, u32),
    dw: Option<Result<Anchors, String>>,
    dw_for: Option<usize>,
    dw_who: String,
    dw_loc_filter: String,
    dw_kind: String,
    dw_loc: Option<usize>,
    dw_map: String,
    dw_xyz: [f32; 3],
    dw_angle: f32,
    dw_npc_filter: String,
    dw_flag_query: String,
    dw_flag_id: u32,
    t_cat: Cat,
    t_filter: String,
    t_qty: u32,
    t_search: String,
    t_compare: Vec<String>,
    t_roster: Vec<(String, u32, u32)>,
    t_roster_for: usize,
}

impl Default for App {
    fn default() -> Self {
        App {
            save: None,
            game: Game::Ds3,
            tab: Tab::Character,
            status: "Open a decrypted PS4 save (Apollo Save Tool / Save Wizard) or a PC .sl2 to begin.".into(),
            blocks: vec![],
            fixed: vec![],
            tables: vec![],
            table: 0,
            inv_filter: String::new(),
            inv_slot: None,
            swap_query: String::new(),
            add_query: String::new(),
            add_qty: 1,
            add_pick: None,
            add_inf: 0,
            add_lvl: 0,
            re_for: None,
            re_inf: 0,
            re_lvl: 0,
            worlds: vec![],
            world_sel: 0,
            world_filter: String::new(),
            selected: 0,
            keep_level: true,
            name_query: String::new(),
            name_hits: vec![],
            find_input: String::new(),
            find_width: 4,
            find_window: 0x200,
            find_results: vec![],
            find_values: vec![],
            edit_offset: "0x0".into(),
            edit_width: 4,
            edit_value: 0,
            hex_offset: "0x0".into(),
            ds1_for: None,
            ds1_name: String::new(),
            ds1_hours: 0,
            ds1_mins: 0,
            ds1_estus: (0, 5),
            dw: None,
            dw_for: None,
            dw_who: String::new(),
            dw_loc_filter: String::new(),
            dw_kind: "All".into(),
            dw_loc: None,
            dw_map: "m10_02_00_00".into(),
            dw_xyz: [0.0; 3],
            dw_angle: 0.0,
            dw_npc_filter: String::new(),
            dw_flag_query: String::new(),
            dw_flag_id: 0,
            t_cat: Cat::Ring,
            t_filter: String::new(),
            t_qty: 99,
            t_search: String::new(),
            t_compare: Vec::new(),
            t_roster: Vec::new(),
            t_roster_for: usize::MAX,
        }
    }
}

impl App {
    fn open(&mut self) {
        let Some(path) = rfd::FileDialog::new().set_title("Open decrypted save").pick_file() else { return };
        self.load_path(&path);
    }

    fn load_path(&mut self, path: &std::path::Path) {
        match SaveFile::load(path) {
            Ok(sf) => {
                self.status = format!("Loaded {} ({} bytes)", path.display(), sf.data.len());
                // Pick the game whose character name check passes, if the current one finds none.
                let named = |g: Game| g != Game::Sekiro && scan_stats(&sf.data, g).iter().any(|b| b.name.is_some());
                if !named(self.game) {
                    if let Some(g) = Game::ALL.into_iter().find(|&g| named(g)) {
                        self.game = g;
                        self.status.push_str(&format!(" — detected {}", g.name()));
                    }
                }
                self.save = Some(sf);
                self.rescan();
                self.find_results.clear();
                self.name_hits.clear();
            }
            Err(e) => self.status = format!("Error: {e:#}"),
        }
    }

    fn rescan(&mut self) {
        let Some(sf) = &self.save else { return };
        self.blocks = if self.game == Game::Sekiro { vec![] } else { scan_stats(&sf.data, self.game) };
        self.fixed = fixed_blocks(sf, self.game);
        self.tables = inventory::discover(&sf.data, db(self.game));
        self.worlds = world::worlds(sf, self.game);
        self.dw = None;
        self.dw_for = None;
        self.world_sel = 0;
        self.selected = 0;
        self.table = 0;
        self.inv_slot = None;
    }

    fn top_bar(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            if ui.button("📂 Open…").clicked() {
                self.open();
            }
            let before = self.game;
            egui::ComboBox::from_id_salt("game").selected_text(self.game.name()).width(300.0).show_ui(ui, |ui| {
                for g in Game::ALL {
                    ui.selectable_value(&mut self.game, g, g.name());
                }
            });
            if before != self.game {
                self.rescan();
            }
            let dirty = self.save.as_ref().map_or(0, |s| s.changed_bytes());
            if ui.add_enabled(dirty > 0, egui::Button::new(format!("💾 Save ({dirty} bytes changed)"))).clicked() {
                if let Some(sf) = &mut self.save {
                    self.status = match sf.save() {
                        Ok(m) => m,
                        Err(e) => format!("Save failed: {e:#}"),
                    };
                }
            }
            if ui.add_enabled(dirty > 0, egui::Button::new("↺ Revert")).clicked() {
                if let Some(sf) = &mut self.save {
                    sf.data = sf.original.clone();
                    self.status = "Reverted unsaved changes.".into();
                }
                self.rescan();
            }
        });
        ui.horizontal(|ui| {
            ui.selectable_value(&mut self.tab, Tab::Character, "Character");
            ui.selectable_value(&mut self.tab, Tab::Inventory, format!("Inventory ({} tables)", self.tables.len()));
            ui.selectable_value(&mut self.tab, Tab::World, "World (bonfires, bosses…)");
            ui.selectable_value(&mut self.tab, Tab::Finder, "Value finder");
            ui.selectable_value(&mut self.tab, Tab::Hex, "Hex editor");
            ui.selectable_value(&mut self.tab, Tab::Tools, "Tools");
            ui.selectable_value(&mut self.tab, Tab::Info, "File info");
        });
    }

    fn character(&mut self, ui: &mut egui::Ui) {
        let Some(sf) = self.save.as_mut() else { return };
        for fb in self.fixed.iter_mut() {
            ui.heading(format!("Slot: {}", fb.label));
            egui::Grid::new(format!("fixed{}", fb.label)).num_columns(3).striped(true).show(ui, |ui| {
                for f in fb.fields.iter_mut() {
                    ui.label(f.name.as_str());
                    let max = match f.width { 1 => 99, _ => 999_999_999 };
                    if ui.add(egui::DragValue::new(&mut f.value).range(0..=max)).changed() {
                        let _ = write_uint(&mut sf.data, f.offset, f.width, f.value);
                    }
                    ui.monospace(format!("@0x{:X}", f.offset));
                    ui.end_row();
                }
            });
            ui.separator();
        }
        if self.game == Game::Sekiro {
            if self.fixed.is_empty() {
                ui.colored_label(egui::Color32::YELLOW, "No Sekiro character slot recognised at the known offsets.");
            }
            ui.label("Anything else: use the Value finder with numbers you can see in game:");
            ui.label(self.game.value_hints());
            return;
        }
        ui.horizontal(|ui| {
            ui.label("Character name (optional, helps pick the right slot):");
            if ui.text_edit_singleline(&mut self.name_query).changed() {
                self.name_hits = find_utf16(&sf.data, &self.name_query);
            }
            if !self.name_query.is_empty() {
                ui.label(format!("{} hit(s)", self.name_hits.len()));
            }
        });
        if self.blocks.is_empty() {
            ui.colored_label(egui::Color32::YELLOW, "No stat blocks found. Check the game selection and that the file is decrypted.");
            return;
        }
        ui.separator();
        egui::SidePanel::left("blocks").resizable(true).default_width(330.0).show_inside(ui, |ui| {
            ui.heading("Candidates");
            ui.small("Ranked by confidence. Match one to your in-game stats.");
            egui::ScrollArea::vertical().show(ui, |ui| {
                for (i, b) in self.blocks.iter().enumerate() {
                    let near = self.name_hits.iter().map(|&h| h.abs_diff(b.base)).min();
                    let mut txt = format!("#{i} SL {} @0x{:X}  [{}]", b.level.value, b.base, b.layout.name);
                    if let Some(n) = &b.name {
                        txt = format!("{n} — {txt}");
                    }
                    if let Some(d) = near {
                        txt.push_str(&format!("  name ±0x{d:X}"));
                    }
                    ui.selectable_value(&mut self.selected, i, txt);
                }
            });
        });
        let Some(b) = self.blocks.get_mut(self.selected) else { return };
        ui.heading(format!("Block #{} — {}", self.selected, b.layout.name));
        if let Some(n) = &b.name {
            ui.colored_label(egui::Color32::LIGHT_GREEN, format!("✔ Character name found where expected: {n}"));
        }
        if !b.layout.labelled {
            ui.colored_label(egui::Color32::LIGHT_YELLOW, "Generic layout: stat names unknown. Compare the values to your in-game stat screen.");
        }
        ui.checkbox(&mut self.keep_level, "Keep Soul Level consistent with stats (recommended — mismatches can flag the save)");
        let mut changed = false;
        egui::Grid::new("stats").num_columns(3).striped(true).show(ui, |ui| {
            for f in b.stats.iter_mut() {
                ui.label(&f.name);
                changed |= ui.add(egui::DragValue::new(&mut f.value).range(1..=99)).changed();
                ui.monospace(format!("@0x{:X}", f.offset));
                ui.end_row();
            }
            ui.label(egui::RichText::new("Soul Level").strong());
            let lvl_resp = ui.add_enabled(!self.keep_level, egui::DragValue::new(&mut b.level.value).range(1..=self.game.max_level()));
            changed |= lvl_resp.changed();
            ui.monospace(format!("@0x{:X} (u{})", b.level.offset, b.level.width * 8));
            ui.end_row();
            for f in b.extras.iter_mut() {
                ui.label(&f.name);
                if let Some(ch) = crate::games::choices(self.game, &f.name) {
                    let cur = ch.iter().find(|c| c.0 == f.value).map_or(format!("{} (unknown)", f.value), |c| c.1.to_string());
                    egui::ComboBox::from_id_salt(("extra", f.offset)).selected_text(cur).show_ui(ui, |ui| {
                        for (v, n) in ch {
                            changed |= ui.selectable_value(&mut f.value, *v, *n).changed();
                        }
                    });
                } else {
                    let max = if f.width == 1 { 255 } else if f.width == 2 { 65_535 } else { 999_999_999u32 };
                    changed |= ui.add(egui::DragValue::new(&mut f.value).range(0..=max)).changed();
                }
                ui.monospace(format!("@0x{:X}", f.offset));
                ui.end_row();
            }
        });
        if changed {
            if self.keep_level {
                b.level.value = b.expected_level().clamp(1, self.game.max_level() as i64) as u32;
            }
            let mut err = None;
            for f in b.all_fields_mut() {
                if let Err(e) = write_uint(&mut sf.data, f.offset, f.width, f.value) {
                    err = Some(format!("{}: {e}", f.name));
                }
            }
            if let Some(e) = err {
                self.status = e;
            }
        }
        ui.add_space(8.0);
        ui.small("Max HP/FP/Stamina are recalculated by the game from your stats when it loads the save.");
        if self.game == Game::Ds1r {
            let base = b.base;
            let named = b.name.is_some();
            if named {
                ui.separator();
                self.ds1_extra(ui, base);
            }
        }
    }

    /// DS1R: name, play time, covenant, NG+, Estus and equipment for the character at `base`.
    fn ds1_extra(&mut self, ui: &mut egui::Ui, base: usize) {
        let Some(sf) = self.save.as_mut() else { return };
        let probe = Character { base, name: String::new() };
        let c = Character { base, name: ds1char::name(&sf.data, &probe) };
        if self.ds1_for != Some(base) {
            self.ds1_for = Some(base);
            self.ds1_name = c.name.clone();
            let ms = ds1char::play_time_ms(&sf.data, &c);
            self.ds1_hours = ms / 3_600_000;
            self.ds1_mins = ms / 60_000 % 60;
            self.ds1_estus = self
                .tables
                .get(self.table)
                .and_then(|t| ds1char::estus(&sf.data, t))
                .map_or((0, 5), |(e, l, _)| (l, e.qty.unwrap_or(5)));
        }
        let mut status = None;
        ui.heading("Character details");
        egui::Grid::new("ds1extra").num_columns(3).striped(true).show(ui, |ui| {
            ui.label("Name");
            ui.add(egui::TextEdit::singleline(&mut self.ds1_name).char_limit(ds1char::NAME_MAX).desired_width(160.0));
            if ui.add_enabled(self.ds1_name != c.name, egui::Button::new("Rename")).clicked() {
                status = Some(match ds1char::set_name(&mut sf.data, &c, &self.ds1_name) {
                    Ok(()) => format!("Renamed to {} (unsaved). The load screen updates after the next in-game save.", self.ds1_name),
                    Err(e) => format!("Error: {e:#}"),
                });
            }
            ui.end_row();

            ui.label("Play time");
            ui.horizontal(|ui| {
                ui.add(egui::DragValue::new(&mut self.ds1_hours).range(0..=999).suffix(" h"));
                ui.add(egui::DragValue::new(&mut self.ds1_mins).range(0..=59).suffix(" min"));
            });
            if ui.button("Set").clicked() {
                let ms = self.ds1_hours * 3_600_000 + self.ds1_mins * 60_000;
                status = Some(match ds1char::set_play_time_ms(&mut sf.data, &c, ms) {
                    Ok(()) => format!("Play time set to {}:{:02} (unsaved)", self.ds1_hours, self.ds1_mins),
                    Err(e) => format!("Error: {e:#}"),
                });
            }
            ui.end_row();

            ui.label("Class");
            ui.label(*ds1char::CLASSES.get(ds1char::byte(&sf.data, &c, ds1char::CLASS) as usize).unwrap_or(&"?"));
            ui.label("");
            ui.end_row();

            ui.label("Covenant");
            let mut cov = ds1char::byte(&sf.data, &c, ds1char::COVENANT);
            let before = cov;
            egui::ComboBox::from_id_salt("ds1cov")
                .selected_text(*ds1char::COVENANTS.get(cov as usize).unwrap_or(&"?"))
                .show_ui(ui, |ui| {
                    for (i, n) in ds1char::COVENANTS.iter().enumerate() {
                        ui.selectable_value(&mut cov, i as u32, *n);
                    }
                });
            if cov != before {
                status = Some(match ds1char::set_covenant(&mut sf.data, &c, cov) {
                    Ok(()) => format!("Covenant: {} (unsaved)", ds1char::COVENANTS[cov as usize]),
                    Err(e) => format!("Error: {e:#}"),
                });
            }
            ui.small("covenant rank isn't editable yet");
            ui.end_row();

            ui.label("NG+ cycle");
            let mut ng = ds1char::byte(&sf.data, &c, ds1char::NG);
            if ui.add(egui::DragValue::new(&mut ng).range(0..=7)).changed() {
                if let Err(e) = ds1char::set_ng(&mut sf.data, &c, ng) {
                    status = Some(format!("Error: {e:#}"));
                }
            }
            ui.small("0 = first playthrough");
            ui.end_row();

            if let Some(t) = self.tables.get(self.table).cloned() {
                if ds1char::estus(&sf.data, &t).is_some() {
                    ui.label("Estus Flask");
                    ui.horizontal(|ui| {
                        ui.add(egui::DragValue::new(&mut self.ds1_estus.0).range(0..=7).prefix("+"));
                        ui.add(egui::DragValue::new(&mut self.ds1_estus.1).range(1..=20).suffix(" charges"));
                    });
                    if ui.button("Set").clicked() {
                        status = Some(match ds1char::set_estus(sf, &t, self.ds1_estus.0, self.ds1_estus.1) {
                            Ok(m) => m,
                            Err(e) => format!("Error: {e:#}"),
                        });
                    }
                    ui.end_row();
                }
            }
        });

        let Some(t) = self.tables.get(self.table).cloned() else { return };
        ui.add_space(6.0);
        ui.heading("Equipment");
        if let Err(e) = ds1char::check_equipment(&sf.data, &c, &t) {
            ui.colored_label(egui::Color32::YELLOW, format!("{e:#}"));
            return;
        }
        let idb = db(Game::Ds1r);
        let entries = inventory::entries(&sf.data, idb, &t);
        let eq = ds1char::equipment(&sf.data, &c);
        let label_of = |id: u32| -> String {
            if id == u32::MAX { "—".into() } else { idb.lookup(id).map(|h| h.name).unwrap_or(format!("id {id}")) }
        };
        let mut pick: Option<(usize, Option<usize>)> = None;
        egui::ScrollArea::vertical().id_salt("ds1eq").max_height(380.0).show(ui, |ui| {
            egui::Grid::new("ds1equip").num_columns(2).striped(true).show(ui, |ui| {
                for e in &eq {
                    let (label, kind) = ds1char::SLOTS[e.slot];
                    ui.label(label);
                    if kind == ds1char::SlotKind::Hair {
                        ui.label(idb.get(Cat::Armor, e.id).map(|h| h.name).unwrap_or("—".into()));
                        ui.end_row();
                        continue;
                    }
                    egui::ComboBox::from_id_salt(("ds1slot", e.slot)).width(320.0).selected_text(label_of(e.id)).show_ui(ui, |ui| {
                        if ui.selectable_label(false, "(unequip)").clicked() {
                            pick = Some((e.slot, None));
                        }
                        for (i, x) in entries.iter().enumerate() {
                            let Some(h) = &x.hit else { continue };
                            if ds1char::slot_accepts(kind, h.cat, x.raw) && ui.selectable_label(x.raw == e.id && ds1char::index_of(&sf.data, x) == e.index, &h.name).clicked() {
                                pick = Some((e.slot, Some(i)));
                            }
                        }
                    });
                    ui.end_row();
                }
            });
        });
        if let Some((slot, i)) = pick {
            status = Some(match ds1char::equip(&mut sf.data, &c, &t, slot, i.map(|i| &entries[i])) {
                Ok(m) => m,
                Err(e) => format!("Error: {e:#}"),
            });
        }
        if let Some(s) = status {
            self.status = s;
        }
    }

    fn inventory(&mut self, ui: &mut egui::Ui) {
        let Some(sf) = self.save.as_mut() else { return };
        let idb = db(self.game);
        if self.tables.is_empty() {
            ui.colored_label(egui::Color32::YELLOW, "No inventory found. Check the game selection and that the file is decrypted.");
            return;
        }
        ui.horizontal(|ui| {
            ui.label("Table:");
            let cur = &self.tables[self.table.min(self.tables.len() - 1)];
            egui::ComboBox::from_id_salt("tbl")
                .selected_text(format!("#{} @0x{:X} ({} items)", self.table, cur.first, cur.hits))
                .show_ui(ui, |ui| {
                    for (i, t) in self.tables.iter().enumerate() {
                        ui.selectable_value(&mut self.table, i, format!("#{i} @0x{:X} — {} items, stride {}", t.first, t.hits, t.stride));
                    }
                });
            ui.label("Filter:");
            ui.text_edit_singleline(&mut self.inv_filter);
        });
        ui.small(format!("{} known items for {}. Tables are found by matching runs of real item ids. A character usually has an inventory table plus a storage box.", idb.len(), self.game.name()));
        let t = self.tables[self.table.min(self.tables.len() - 1)].clone();
        let entries = inventory::entries(&sf.data, idb, &t);
        let filter = self.inv_filter.to_lowercase();
        ui.separator();
        let mut added = false;
        egui::SidePanel::right("swap").resizable(true).default_width(340.0).show_inside(ui, |ui| {
            ui.heading("Add a new item");
            ui.horizontal(|ui| {
                ui.label("Search:");
                ui.text_edit_singleline(&mut self.add_query);
            });
            ui.horizontal(|ui| {
                ui.label("Quantity:");
                ui.add(egui::DragValue::new(&mut self.add_qty).range(1..=999));
            });
            if !self.add_query.trim().is_empty() {
                egui::ScrollArea::vertical().id_salt("addlist").max_height(260.0).show(ui, |ui| {
                    for (c, id, name) in idb.search(self.add_query.trim(), None, 80) {
                        let ok = additem::can_add(self.game, c);
                        ui.horizontal(|ui| {
                            if ui.add_enabled(ok, egui::Button::new("+ Add")).clicked() {
                                self.status = match additem::add(sf, self.game, &t, c, id, self.add_qty) {
                                    Ok(m) => {
                                        added = true;
                                        m
                                    }
                                    Err(err) => format!("Not added: {err}"),
                                };
                            }
                            let picked = self.add_pick == Some((c, id));
                            let up = reinforce::options(self.game, c, id).upgradable();
                            let label = format!("{name}  [{} {id}]{}", c.label(), if up { "  ⚒" } else { "" });
                            if ui.selectable_label(picked, label).on_hover_text(if up { "Click to choose upgrade level / infusion" } else { "" }).clicked() {
                                self.add_pick = Some((c, id));
                                self.add_inf = 0;
                                self.add_lvl = 0;
                            }
                        });
                    }
                });
            }
            if let Some((c, id)) = self.add_pick {
                let opts = reinforce::options(self.game, c, id);
                if opts.upgradable() && additem::can_add(self.game, c) {
                    let name = idb.get(c, id).map(|h| h.name).unwrap_or_default();
                    ui.group(|ui| {
                        ui.strong(format!("Reinforce {name}"));
                        reinforce_picker(ui, "addinf", &opts, &mut self.add_inf, &mut self.add_lvl);
                        let path = opts.paths.iter().find(|p| p.infusion == self.add_inf).map(|p| p.name.clone()).unwrap_or_default();
                        if ui.button(format!("+ Add {name} ({path} +{})", self.add_lvl)).clicked() {
                            self.status = match additem::add_reinforced(sf, self.game, &t, c, id, self.add_qty, self.add_inf, self.add_lvl) {
                                Ok(m) => {
                                    added = true;
                                    m
                                }
                                Err(err) => format!("Not added: {err}"),
                            };
                        }
                    });
                }
            }
            ui.separator();
            let Some(e) = self.inv_slot.and_then(|i| entries.get(i)).cloned() else {
                ui.label("Select a slot in the list to replace its item.");
                return;
            };
            let Some(h) = e.hit.clone() else { return };
            ui.heading(&h.name);
            let opts = reinforce::options(self.game, h.cat, h.id);
            if opts.upgradable() {
                let slot = self.inv_slot.unwrap_or(0);
                if self.re_for != Some((slot, e.raw)) {
                    let (inf, lvl) = additem::current_reinforce(&sf.data, self.game, &e);
                    (self.re_inf, self.re_lvl, self.re_for) = (inf, lvl, Some((slot, e.raw)));
                }
                ui.group(|ui| {
                    ui.strong("Reinforce");
                    reinforce_picker(ui, "reinf", &opts, &mut self.re_inf, &mut self.re_lvl);
                    if ui.button("Apply").clicked() {
                        self.status = match additem::set_reinforce(sf, self.game, &t, &e, self.re_inf, self.re_lvl) {
                            Ok(m) => m,
                            Err(err) => format!("Not changed: {err}"),
                        };
                        self.re_for = None;
                    }
                });
            } else if matches!(h.cat, Cat::Weapon | Cat::Armor) {
                ui.small("This item can't be reinforced.");
            }
            if !inventory::can_replace(self.game, h.cat) {
                ui.label(format!("{} entries are linked to an item-handle table in this game; only quantity can be changed safely.", h.cat.label()));
                return;
            }
            ui.label(format!("Replace with another {}:", h.cat.label()));
            ui.text_edit_singleline(&mut self.swap_query);
            egui::ScrollArea::vertical().show(ui, |ui| {
                for (c, id, name) in idb.search(&self.swap_query, Some(h.cat), 60) {
                    if ui.button(format!("{name}  ({id})")).clicked() {
                        self.status = match inventory::replace(&mut sf.data, idb, &t, &e, c, id) {
                            Ok(()) => format!("Replaced {} with {name} (unsaved).", h.name),
                            Err(err) => format!("{err}"),
                        };
                    }
                }
            });
        });
        if added {
            let keep = self.table;
            self.tables = inventory::discover(&self.save.as_ref().unwrap().data, idb);
            self.table = keep.min(self.tables.len().saturating_sub(1));
            return;
        }
        let Some(sf) = self.save.as_mut() else { return };
        egui::ScrollArea::vertical().show(ui, |ui| {
            egui::Grid::new("inv").striped(true).num_columns(5).show(ui, |ui| {
                for h in ["Slot", "Category", "Item", "Qty", "Offset"] {
                    ui.strong(h);
                }
                ui.end_row();
                for (k, e) in entries.iter().enumerate() {
                    let Some(h) = &e.hit else { continue };
                    if !filter.is_empty() && !h.name.to_lowercase().contains(&filter) {
                        continue;
                    }
                    ui.label(k.to_string());
                    ui.label(h.cat.label());
                    if ui.selectable_label(self.inv_slot == Some(k), &h.name).clicked() {
                        self.inv_slot = Some(k);
                    }
                    match e.qty {
                        Some(mut q) => {
                            if ui.add(egui::DragValue::new(&mut q).range(1..=999)).changed() {
                                if let Err(err) = inventory::set_qty(&mut sf.data, &t, e, q) {
                                    self.status = err.to_string();
                                }
                            }
                        }
                        None => {
                            ui.label("-");
                        }
                    }
                    ui.monospace(format!("0x{:X}", e.id_off));
                    ui.end_row();
                }
            });
        });
    }

    fn world(&mut self, ui: &mut egui::Ui) {
        if self.game == Game::Ds1r && self.save.is_some() {
            self.ds1_pick_character();
            egui::ScrollArea::vertical().id_salt("ds1world").show(ui, |ui| self.ds1_world(ui));
            return;
        }
        let Some(sf) = self.save.as_mut() else { return };
        if self.worlds.is_empty() {
            ui.label(match self.game {
                Game::Ds2 => "No bonfire list found in this file. DS2 keeps bonfires in the world data: on PS4 that is a different userdata file from the character one, so open the other files from the same save.",
                Game::Sekiro => "No Sekiro character slot found in this file (the Character tab must show its fields first).",
                _ => "No world-flag block found in this file.",
            });
            return;
        }
        ui.horizontal(|ui| {
            egui::ComboBox::from_id_salt("worldsel").selected_text(self.worlds[self.world_sel.min(self.worlds.len() - 1)].label.clone()).show_ui(ui, |ui| {
                for (i, w) in self.worlds.iter().enumerate() {
                    ui.selectable_value(&mut self.world_sel, i, w.label.clone());
                }
            });
            ui.label("Filter:");
            ui.text_edit_singleline(&mut self.world_filter);
        });
        let w = self.worlds[self.world_sel.min(self.worlds.len() - 1)].clone();
        if let Some((o, n)) = w.ng {
            if let Some(mut v) = read_uint(&sf.data, o, n) {
                ui.horizontal(|ui| {
                    ui.label("NG+ cycle:");
                    if ui.add(egui::DragValue::new(&mut v).range(0..=7)).changed() {
                        let _ = world::set_ng(&mut sf.data, &w, v);
                    }
                });
            }
        }
        ui.small(match self.game {
            Game::Ds2 => "Tick a bonfire to light it: lit bonfires can be warped to. Your original save is backed up on the first save.",
            Game::Sekiro => "Tick a Sculptor's Idol to unlock it for travel. Untick a boss to revive it. Your original save is backed up on the first save.",
            _ => "Untick a boss to revive it. Changing NPC and boss flags can skip quest steps. Your original save is backed up on the first save.",
        });
        ui.horizontal(|ui| {
            if w.flags.iter().any(world::is_boss_flag) && ui.button("Revive all bosses").clicked() {
                let n = world::revive_all_bosses(&mut sf.data, &w);
                self.status = format!("Cleared {n} boss-defeated flag(s) (unsaved). Boss souls and drops are not given again.");
            }
            if self.game == Game::Ds2 && ui.button("Light every bonfire").clicked() {
                w.flags.iter().for_each(|f| { let _ = f.set(&mut sf.data, true); });
                self.status = "All bonfires lit (unsaved)".into();
            }
            if self.game == Game::Sekiro && ui.button("Unlock every Sculptor's Idol").clicked() {
                w.flags.iter().filter(|f| f.group.starts_with("Sculptor")).for_each(|f| { let _ = f.set(&mut sf.data, true); });
                self.status = "All Sculptor's Idols unlocked (unsaved)".into();
            }
        });
        if self.game == Game::Ds3 {
            let npcs = world::ds3_npcs(&w);
            if !npcs.is_empty() {
                egui::CollapsingHeader::new("NPCs: revive").id_salt("ds3npcs").show(ui, |ui| {
                    if ui.button("Revive every dead or hostile NPC").clicked() {
                        let mut n = 0;
                        for npc in &npcs {
                            let st = npc.status(&sf.data);
                            if (st == "Dead" || st == "Hostile") && npc.revive(&mut sf.data).is_ok() {
                                n += 1;
                            }
                        }
                        self.status = format!("Revived {n} NPC(s) (unsaved)");
                    }
                    egui::Grid::new("ds3npcgrid").num_columns(3).striped(true).show(ui, |ui| {
                        for npc in &npcs {
                            let st = npc.status(&sf.data);
                            ui.label(&npc.name);
                            ui.label(&st);
                            if ui.add_enabled(st == "Dead" || st == "Hostile", egui::Button::new("Revive")).clicked() {
                                self.status = match npc.revive(&mut sf.data) {
                                    Ok(()) => format!("{} revived (unsaved)", npc.name),
                                    Err(e) => format!("Error: {e:#}"),
                                };
                            }
                            ui.end_row();
                        }
                    });
                    ui.small("Revive clears the killed/attacked flags and sets the NPC friendly. The NPC states below are from The Grand Archives table; flags marked ? are unconfirmed.");
                });
            }
        }
        let filt = self.world_filter.to_lowercase();
        let mut groups: Vec<String> = Vec::new();
        for f in &w.flags {
            if !groups.contains(&f.group) {
                groups.push(f.group.clone());
            }
        }
        egui::ScrollArea::vertical().show(ui, |ui| {
            for g in groups {
                let flags: Vec<&world::Flag> = w
                    .flags
                    .iter()
                    .filter(|f| f.group == g && (filt.is_empty() || f.name.to_lowercase().contains(&filt) || g.to_lowercase().contains(&filt)))
                    .collect();
                if flags.is_empty() {
                    continue;
                }
                let on = flags.iter().filter(|f| f.is_on(&sf.data)).count();
                egui::CollapsingHeader::new(format!("{g}  ({on}/{})", flags.len())).id_salt(&g).show(ui, |ui| {
                    ui.horizontal(|ui| {
                        if ui.small_button("All on").clicked() {
                            flags.iter().for_each(|f| { let _ = f.set(&mut sf.data, true); });
                        }
                        if ui.small_button("All off").clicked() {
                            flags.iter().for_each(|f| { let _ = f.set(&mut sf.data, false); });
                        }
                    });
                    for f in &flags {
                        let mut v = f.is_on(&sf.data);
                        if ui.checkbox(&mut v, &f.name).changed() {
                            let _ = f.set(&mut sf.data, v);
                        }
                    }
                });
            }
        });
    }

    /// Locate the world data of the character selected on the Character tab (or the first
    /// named one), once per character.
    fn ds1_pick_character(&mut self) {
        let Some(sf) = self.save.as_ref() else { return };
        let named = |b: &&StatBlock| b.name.is_some();
        let Some(b) = self.blocks.get(self.selected).filter(named).or_else(|| self.blocks.iter().find(named)) else {
            self.dw = Some(Err("no character with a readable name was found".into()));
            return;
        };
        if self.dw_for == Some(b.base) {
            return;
        }
        let c = Character { base: b.base, name: b.name.clone().unwrap_or_default() };
        self.dw_for = Some(b.base);
        self.dw_who = c.name.clone();
        self.dw = Some(ds1world::locate(&sf.data, &c).map_err(|e| format!("{e:#}")));
        if let Some(Ok(a)) = &self.dw {
            let p = ds1world::place(&sf.data, a);
            self.dw_map = ds1world::map_key(p.map);
            self.dw_xyz = p.pos;
            self.dw_angle = p.angle.to_degrees();
        }
    }

    fn ds1_world(&mut self, ui: &mut egui::Ui) {
        let Some(sf) = self.save.as_mut() else { return };
        let a = match &self.dw {
            Some(Ok(a)) => a.clone(),
            Some(Err(e)) => {
                ui.colored_label(egui::Color32::YELLOW, format!("World editing unavailable: {e}"));
                return;
            }
            None => return,
        };
        let mut status: Option<String> = None;
        let here = ds1world::place(&sf.data, &a);
        let here_key = ds1world::map_key(here.map);
        let rid = ds1world::respawn(&sf.data, &a);
        ui.heading(format!("Where {} is", self.dw_who));
        ui.small("To edit another character in this file, select it on the Character tab.");
        ui.label(format!(
            "{} ({})   position {:.1}, {:.1}, {:.1}   facing {:.0}°   ·   respawn: {}   ·   deaths: {}",
            ds1world::area_name(&here_key),
            here_key,
            here.pos[0],
            here.pos[1],
            here.pos[2],
            here.angle.to_degrees(),
            ds1world::respawns().iter().find(|r| r.0 == rid).map_or("?", |r| r.1.as_str()),
            ds1world::deaths(&sf.data, &a)
        ));
        ui.small("Warping changes where the game puts you when you load this save. Save, then continue the game from the menu.");
        ui.separator();

        egui::CollapsingHeader::new("Warp anywhere").default_open(true).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label("Search:");
                ui.text_edit_singleline(&mut self.dw_loc_filter);
                egui::ComboBox::from_id_salt("dwkind").selected_text(self.dw_kind.clone()).show_ui(ui, |ui| {
                    for k in ["All", "Bonfire", "Boss arena", "Boss", "NPC", "Spawn point"] {
                        ui.selectable_value(&mut self.dw_kind, k.to_string(), k);
                    }
                });
            });
            let filt = self.dw_loc_filter.to_lowercase();
            egui::ScrollArea::vertical().id_salt("dwlocs").max_height(220.0).show(ui, |ui| {
                for (i, l) in ds1world::locations().iter().enumerate() {
                    if self.dw_kind != "All" && l.kind != self.dw_kind {
                        continue;
                    }
                    let text = format!("{}  ·  {}  ·  {}", l.area, l.kind, l.name);
                    if !filt.is_empty() && !text.to_lowercase().contains(&filt) {
                        continue;
                    }
                    if ui.selectable_label(self.dw_loc == Some(i), text).clicked() {
                        self.dw_loc = Some(i);
                    }
                }
            });
            if let Some(l) = self.dw_loc.and_then(|i| ds1world::locations().get(i)) {
                if ui.button(format!("⇢ Warp to {}", l.name)).clicked() {
                    status = Some(match ds1world::warp(&mut sf.data, &a, l) {
                        Ok(m) => m,
                        Err(e) => format!("Error: {e:#}"),
                    });
                }
            }
            ui.add_space(4.0);
            ui.label("Or any coordinates:");
            ui.horizontal(|ui| {
                let mut maps: Vec<&str> = ds1world::locations().iter().map(|l| l.map.as_str()).collect();
                maps.dedup();
                egui::ComboBox::from_id_salt("dwmap").selected_text(format!("{} ({})", ds1world::area_name(&self.dw_map), self.dw_map)).show_ui(ui, |ui| {
                    for m in maps {
                        ui.selectable_value(&mut self.dw_map, m.to_string(), format!("{} ({m})", ds1world::area_name(m)));
                    }
                });
                for (i, axis) in ["X", "Y", "Z"].iter().enumerate() {
                    ui.label(*axis);
                    ui.add(egui::DragValue::new(&mut self.dw_xyz[i]).speed(0.5).max_decimals(2));
                }
                ui.label("facing");
                ui.add(egui::DragValue::new(&mut self.dw_angle).range(-180.0..=180.0).suffix("°"));
                if ui.button("Use current").clicked() {
                    self.dw_map = here_key.clone();
                    self.dw_xyz = here.pos;
                    self.dw_angle = here.angle.to_degrees();
                }
                if ui.button("Warp to coordinates").clicked() {
                    let r = ds1world::map_raw(&self.dw_map)
                        .ok_or_else(|| anyhow::anyhow!("bad map"))
                        .and_then(|map| ds1world::set_place(&mut sf.data, &a, ds1world::Place { map, pos: self.dw_xyz, angle: self.dw_angle.to_radians() }));
                    status = Some(match r {
                        Ok(()) => format!("Warped to {} {:.1} {:.1} {:.1} (unsaved)", self.dw_map, self.dw_xyz[0], self.dw_xyz[1], self.dw_xyz[2]),
                        Err(e) => format!("Error: {e:#}"),
                    });
                }
            });
        });

        egui::CollapsingHeader::new("Respawn point (after dying or a Homeward Bone)").show(ui, |ui| {
            let mut sel = rid;
            egui::ComboBox::from_id_salt("dwresp")
                .width(360.0)
                .selected_text(ds1world::respawns().iter().find(|r| r.0 == rid).map_or("?".to_string(), |r| r.1.clone()))
                .show_ui(ui, |ui| {
                    for (id, n) in ds1world::respawns() {
                        ui.selectable_value(&mut sel, *id, n);
                    }
                });
            if sel != rid {
                status = Some(match ds1world::set_respawn(&mut sf.data, &a, sel) {
                    Ok(()) => "Respawn point changed (unsaved)".into(),
                    Err(e) => format!("Error: {e:#}"),
                });
            }
            ui.small("Any of the game's 67 respawn points, including ones you can't normally warp to.");
        });

        egui::CollapsingHeader::new("Bosses").show(ui, |ui| {
            ui.horizontal(|ui| {
                if ui.button("Revive all bosses").clicked() {
                    for (f, _) in ds1world::bosses() {
                        let _ = ds1world::set_boss(&mut sf.data, &a, *f, false);
                    }
                    status = Some("All bosses revived (unsaved)".into());
                }
                ui.small("Untick a boss to bring it back. Its drops and soul are not given again.");
            });
            egui::Grid::new("dwbosses").num_columns(2).striped(true).show(ui, |ui| {
                for (f, n) in ds1world::bosses() {
                    let mut dead = ds1world::boss_dead(&sf.data, &a, *f);
                    ui.label(n);
                    let label = if dead { "defeated" } else { "alive" };
                    if ui.checkbox(&mut dead, label).changed() {
                        let _ = ds1world::set_boss(&mut sf.data, &a, *f, dead);
                        status = Some(format!("{n}: {} (unsaved)", if dead { "defeated" } else { "revived" }));
                    }
                    ui.end_row();
                }
            });
        });

        egui::CollapsingHeader::new("NPCs and questlines").show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label("Search:");
                ui.text_edit_singleline(&mut self.dw_npc_filter);
                if ui.button("Revive every dead or hostile NPC").clicked() {
                    let mut n = 0;
                    for npc in ds1world::npcs() {
                        let st = ds1world::npc_status(&sf.data, &a, npc);
                        if (st == "Dead" || st == "Hostile") && ds1world::revive_npc(&mut sf.data, &a, npc).is_ok() {
                            n += 1;
                        }
                    }
                    status = Some(format!("Revived {n} NPC(s) (unsaved)"));
                }
            });
            ui.small("Revive keeps quest progress; Restart questline puts the NPC back where a new game starts them.");
            let filt = self.dw_npc_filter.to_lowercase();
            egui::Grid::new("dwnpcs").num_columns(4).striped(true).show(ui, |ui| {
                for npc in ds1world::npcs() {
                    if !filt.is_empty() && !npc.name.to_lowercase().contains(&filt) {
                        continue;
                    }
                    let st = ds1world::npc_status(&sf.data, &a, npc);
                    ui.label(&npc.name);
                    let col = match st.as_str() {
                        "Dead" => egui::Color32::LIGHT_RED,
                        "Hostile" => egui::Color32::from_rgb(255, 170, 80),
                        _ => ui.visuals().text_color(),
                    };
                    ui.colored_label(col, &st);
                    if ui.add_enabled(st == "Dead" || st == "Hostile", egui::Button::new("Revive")).clicked() {
                        status = Some(ds1world::revive_npc(&mut sf.data, &a, npc).map_or_else(|e| format!("Error: {e:#}"), |m| m + " (unsaved)"));
                    }
                    if ui.button("Restart questline").clicked() {
                        status = Some(ds1world::restart_npc(&mut sf.data, &a, npc).map_or_else(|e| format!("Error: {e:#}"), |m| m + " (unsaved)"));
                    }
                    ui.end_row();
                }
            });
        });

        egui::CollapsingHeader::new("Event flags (advanced)").show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label("Flag id:");
                ui.add(egui::DragValue::new(&mut self.dw_flag_id).range(0..=99_999_999));
                match ds1world::get_flag(&sf.data, &a, self.dw_flag_id) {
                    Some(mut v) => {
                        if ui.checkbox(&mut v, ds1world::flag_name(self.dw_flag_id).unwrap_or("on")).changed() {
                            let _ = ds1world::set_flag(&mut sf.data, &a, self.dw_flag_id, v);
                        }
                    }
                    None => {
                        ui.label("not a DS1 flag id");
                    }
                }
            });
            ui.horizontal(|ui| {
                ui.label("Search named flags:");
                ui.text_edit_singleline(&mut self.dw_flag_query);
            });
            let q = self.dw_flag_query.to_lowercase();
            if !q.is_empty() {
                egui::ScrollArea::vertical().id_salt("dwflags").max_height(260.0).show(ui, |ui| {
                    for (id, n, note) in ds1world::named_flags().iter().filter(|f| f.1.to_lowercase().contains(&q) || f.0.to_string().contains(&q)).take(200) {
                        let mut v = ds1world::get_flag(&sf.data, &a, *id).unwrap_or(false);
                        if ui.checkbox(&mut v, format!("{id}  {n}")).on_hover_text(note).changed() {
                            let _ = ds1world::set_flag(&mut sf.data, &a, *id, v);
                        }
                    }
                });
            }
        });

        if let Some(w) = self.worlds.first().cloned() {
            egui::CollapsingHeader::new("Bonfire warp menu unlocks").show(ui, |ui| {
                for f in &w.flags {
                    let mut v = f.is_on(&sf.data);
                    if ui.checkbox(&mut v, format!("{} — {}", f.group, f.name)).changed() {
                        let _ = f.set(&mut sf.data, v);
                    }
                }
            });
        }
        if let Some(s) = status {
            self.status = s;
        }
    }

    fn finder(&mut self, ui: &mut egui::Ui) {
        let Some(sf) = self.save.as_mut() else { return };
        ui.label("Find any number you can see in game, then edit it. Several values (comma-separated) must all appear close together, which narrows results fast.");
        ui.small(format!("Ideas for {}: {}", self.game.name(), self.game.value_hints()));
        ui.horizontal(|ui| {
            ui.label("Values:");
            ui.text_edit_singleline(&mut self.find_input);
            egui::ComboBox::from_id_salt("fw").selected_text(format!("u{}", self.find_width * 8)).show_ui(ui, |ui| {
                for w in [1, 2, 4] {
                    ui.selectable_value(&mut self.find_width, w, format!("u{}", w * 8));
                }
            });
            ui.label("window:");
            ui.add(egui::DragValue::new(&mut self.find_window).range(0x10..=0x10000).hexadecimal(1, false, true));
            if ui.button("🔍 Search").clicked() {
                match self.find_input.split(',').filter(|s| !s.trim().is_empty()).map(parse_num).collect::<anyhow::Result<Vec<u32>>>() {
                    Ok(v) if !v.is_empty() => {
                        self.find_results = find_values(&sf.data, &v, self.find_width, self.find_window as usize, 500);
                        self.status = format!("{} match(es)", self.find_results.len());
                        self.find_values = v;
                    }
                    Ok(_) => self.status = "Enter at least one value.".into(),
                    Err(e) => self.status = format!("{e}"),
                }
            }
        });
        ui.separator();
        let w = self.find_width;
        egui::ScrollArea::vertical().show(ui, |ui| {
            egui::Grid::new("finds").striped(true).show(ui, |ui| {
                for c in &self.find_results {
                    for &o in &c.offsets {
                        let mut v = read_uint(&sf.data, o, w).unwrap_or(0);
                        ui.monospace(format!("@0x{o:08X}"));
                        let max = if w == 4 { u32::MAX } else { (1u32 << (w * 8)) - 1 };
                        if ui.add(egui::DragValue::new(&mut v).range(0..=max)).changed() {
                            let _ = write_uint(&mut sf.data, o, w, v);
                        }
                    }
                    if ui.small_button("hex").clicked() {
                        self.hex_offset = format!("0x{:X}", c.offsets[0] & !0xF);
                        self.edit_offset = format!("0x{:X}", c.offsets[0]);
                        self.tab = Tab::Hex;
                    }
                    ui.end_row();
                }
            });
        });
    }

    fn hex(&mut self, ui: &mut egui::Ui) {
        let Some(sf) = self.save.as_mut() else { return };
        ui.horizontal(|ui| {
            ui.label("View at:");
            ui.text_edit_singleline(&mut self.hex_offset);
            if ui.button("⏶").clicked() {
                let o = parse_num(&self.hex_offset).unwrap_or(0).saturating_sub(0x200);
                self.hex_offset = format!("0x{o:X}");
            }
            if ui.button("⏷").clicked() {
                let o = parse_num(&self.hex_offset).unwrap_or(0).saturating_add(0x200);
                self.hex_offset = format!("0x{o:X}");
            }
        });
        ui.horizontal(|ui| {
            ui.label("Edit offset:");
            ui.text_edit_singleline(&mut self.edit_offset);
            egui::ComboBox::from_id_salt("ew").selected_text(format!("u{}", self.edit_width * 8)).show_ui(ui, |ui| {
                for w in [1, 2, 4] {
                    ui.selectable_value(&mut self.edit_width, w, format!("u{}", w * 8));
                }
            });
            let off = parse_num(&self.edit_offset).ok().map(|o| o as usize);
            if let Some(cur) = off.and_then(|o| read_uint(&sf.data, o, self.edit_width)) {
                ui.label(format!("current = {cur}"));
            }
            ui.add(egui::DragValue::new(&mut self.edit_value));
            if ui.button("Write").clicked() {
                self.status = match off.map(|o| write_uint(&mut sf.data, o, self.edit_width, self.edit_value)) {
                    Some(Ok(())) => "Written (unsaved).".into(),
                    Some(Err(e)) => format!("{e}"),
                    None => "Bad offset".into(),
                };
            }
        });
        ui.separator();
        let start = (parse_num(&self.hex_offset).unwrap_or(0) as usize).min(sf.data.len()) & !0xF;
        let mut text = String::new();
        for row in 0..32 {
            let o = start + row * 16;
            if o >= sf.data.len() {
                break;
            }
            let end = (o + 16).min(sf.data.len());
            let bytes = &sf.data[o..end];
            let hex: Vec<String> = bytes
                .iter()
                .enumerate()
                .map(|(i, b)| if sf.original.get(o + i) != Some(b) { format!("{b:02X}*") } else { format!("{b:02X} ") })
                .collect();
            let ascii: String = bytes.iter().map(|&b| if (0x20..0x7F).contains(&b) { b as char } else { '.' }).collect();
            text.push_str(&format!("{o:08X}  {}  {ascii}\n", hex.join("")));
        }
        ui.monospace(text);
        ui.small("* marks bytes changed since load");
    }

    fn tools(&mut self, ui: &mut egui::Ui) {
        // Cross-game search works without a file.
        egui::CollapsingHeader::new("Item search across all four games").default_open(self.save.is_none()).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label("Name or id:");
                ui.text_edit_singleline(&mut self.t_search);
            });
            if self.t_search.trim().len() >= 2 {
                egui::Grid::new("xsearch").striped(true).num_columns(4).show(ui, |ui| {
                    for (g, c, id, n) in extras::search_all(self.t_search.trim(), 40) {
                        ui.label(g.id());
                        ui.label(c.label());
                        ui.monospace(id.to_string());
                        ui.label(n);
                        ui.end_row();
                    }
                });
            }
        });
        if self.game == Game::Ds1r && self.save.is_some() {
            self.ds1_pick_character();
        }
        let game = self.game;
        let Some(sf) = self.save.as_mut() else {
            ui.label("Open a save to use the other tools.");
            return;
        };
        let mut status: Option<String> = None;
        let mut reload: Option<std::path::PathBuf> = None;
        let block = self.blocks.get(self.selected).cloned();

        egui::CollapsingHeader::new("Presets").default_open(true).show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                if let Some(b) = &block {
                    if ui.button("Max every stat (99)").clicked() {
                        status = Some(extras::max_stats(&mut sf.data, b, game, 99).map_or_else(|e| format!("Error: {e:#}"), |_| "All stats set to 99 (unsaved). Reopen the Character tab to see them.".into()));
                    }
                }
                if ui.button("Unlock every bonfire / idol").clicked() {
                    let n: usize = self.worlds.iter().map(|w| extras::unlock_travel(&mut sf.data, w)).sum();
                    status = Some(format!("{n} warp point(s) unlocked (unsaved)"));
                }
                if ui.button("Mark every boss defeated").clicked() {
                    let mut n: usize = self.worlds.iter().map(|w| extras::kill_all_bosses(&mut sf.data, w)).sum();
                    if let Some(Ok(a)) = &self.dw {
                        for (f, _) in ds1world::bosses() {
                            if !ds1world::boss_dead(&sf.data, a, *f) && ds1world::set_boss(&mut sf.data, a, *f, true).is_ok() {
                                n += 1;
                            }
                        }
                    }
                    status = Some(format!("{n} boss flag(s) set (unsaved). Boss souls are not added."));
                }
                if ui.button("Revive every boss").clicked() {
                    let mut n: usize = self.worlds.iter().map(|w| world::revive_all_bosses(&mut sf.data, w)).sum();
                    if let Some(Ok(a)) = &self.dw {
                        for (f, _) in ds1world::bosses() {
                            if ds1world::boss_dead(&sf.data, a, *f) && ds1world::set_boss(&mut sf.data, a, *f, false).is_ok() {
                                n += 1;
                            }
                        }
                    }
                    status = Some(format!("{n} boss(es) revived (unsaved)"));
                }
            });
            if block.is_none() && game != Game::Sekiro {
                ui.small("Pick a character on the Character tab for the stat preset.");
            }
        });

        egui::CollapsingHeader::new("Give all items of a type").show(ui, |ui| {
            ui.horizontal(|ui| {
                egui::ComboBox::from_id_salt("tcat").selected_text(self.t_cat.label()).show_ui(ui, |ui| {
                    for c in [Cat::Weapon, Cat::Armor, Cat::Ring, Cat::Goods] {
                        ui.selectable_value(&mut self.t_cat, c, c.label());
                    }
                });
                ui.label("name contains:");
                ui.text_edit_singleline(&mut self.t_filter);
                ui.label("stack size (goods):");
                ui.add(egui::DragValue::new(&mut self.t_qty).range(1..=999));
            });
            let items = extras::bundle(game, self.t_cat, self.t_filter.trim());
            ui.small(format!(
                "{} item(s) match. Ones you already have are skipped. Example filters: \"Titanite\", \"Havel\", \"Sorcery\", \"Soul of\". Inventory table used: the one selected on the Inventory tab.",
                items.len()
            ));
            let table = self.tables.get(self.table).cloned();
            let ok = table.is_some() && additem::can_add(game, self.t_cat) && !items.is_empty();
            if ui.add_enabled(ok, egui::Button::new(format!("Add {} item(s)", items.len()))).clicked() {
                if let Some(t) = table {
                    status = Some(match extras::give_all(sf, game, &t, &items, self.t_qty) {
                        Ok((a, sk, None)) => format!("Added {a}, skipped {sk} already owned (unsaved)"),
                        Ok((a, sk, Some(e))) => format!("Added {a}, skipped {sk}, then stopped: {e}"),
                        Err(e) => format!("Error: {e:#}"),
                    });
                }
            }
        });

        egui::CollapsingHeader::new("Export / import a character").show(ui, |ui| {
            match &block {
                None => {
                    ui.label("Pick a character on the Character tab first.");
                }
                Some(b) => {
                    ui.horizontal(|ui| {
                        if ui.button("Export to a file…").clicked() {
                            let name = format!("{}-{}.soulsave.txt", game.id(), b.name.clone().unwrap_or_else(|| "character".into()));
                            if let Some(p) = rfd::FileDialog::new().set_file_name(name).save_file() {
                                status = Some(match std::fs::write(&p, extras::export(sf, game, b)) {
                                    Ok(()) => format!("Exported to {}", p.display()),
                                    Err(e) => format!("Error: {e}"),
                                });
                            }
                        }
                        if ui.button("Import from a file…").clicked() {
                            if let Some(p) = rfd::FileDialog::new().pick_file() {
                                let table = self.tables.get(self.table).cloned();
                                status = Some(match (std::fs::read_to_string(&p), table) {
                                    (Ok(text), Some(t)) => extras::import(sf, game, b, &t, &text).map_or_else(|e| format!("Error: {e:#}"), |m| m + " (unsaved)"),
                                    (Err(e), _) => format!("Error: {e}"),
                                    (_, None) => "No inventory table found in this save".into(),
                                });
                            }
                        }
                    });
                    ui.small("Exports stats and the whole inventory as plain text. Import sets the stats on the selected character and adds the items it doesn't have.");
                }
            }
        });

        egui::CollapsingHeader::new("Compare with another save").show(ui, |ui| {
            if ui.button("Pick the other file…").clicked() {
                if let Some(p) = rfd::FileDialog::new().pick_file() {
                    self.t_compare = match SaveFile::load(&p) {
                        Ok(other) => extras::compare(sf, &other, game),
                        Err(e) => vec![format!("Error: {e:#}")],
                    };
                }
            }
            ui.small("Shows what changed from this file (left) to the other one: stats, flags, items.");
            for l in &self.t_compare {
                ui.label(l);
            }
        });

        let hist = extras::history(&sf.path);
        egui::CollapsingHeader::new(format!("Backup history ({} version(s))", hist.len())).show(ui, |ui| {
            ui.small("Every save keeps the version it replaced. Restoring also keeps the current file, so nothing is lost.");
            for (p, label, size) in &hist {
                ui.horizontal(|ui| {
                    ui.label(format!("{label}  ·  {size} bytes"));
                    if ui.button("Restore").clicked() {
                        match extras::restore(&sf.path, p) {
                            Ok(m) => {
                                status = Some(m);
                                reload = Some(sf.path.clone());
                            }
                            Err(e) => status = Some(format!("Error: {e:#}")),
                        }
                    }
                });
            }
        });

        if matches!(game, Game::Ds2 | Game::Ds3) {
            let roster = extras::roster(sf, game);
            egui::CollapsingHeader::new("Load screen: names and play time").show(ui, |ui| {
                if roster.is_empty() {
                    ui.label(if game == Game::Ds3 {
                        "No load-screen list in this file. On PS4 it is userdata0010; on PC it is inside the .sl2."
                    } else {
                        "No load-screen list in this file. On PC it is inside the .sl2; on PS4 open the save's first userdata file."
                    });
                    return;
                }
                if self.t_roster_for != sf.data.len() ^ roster.len() || self.t_roster.len() != roster.len() {
                    self.t_roster = roster.iter().map(|e| {
                        let t = read_uint(&sf.data, e.time_off, 4).unwrap_or(0);
                        (e.name.clone(), t / 3600, t % 3600 / 60)
                    }).collect();
                    self.t_roster_for = sf.data.len() ^ roster.len();
                }
                egui::Grid::new("roster").num_columns(4).show(ui, |ui| {
                    for (e, (name, h, m)) in roster.iter().zip(self.t_roster.iter_mut()) {
                        ui.label(format!("Slot {}", e.slot + 1));
                        ui.text_edit_singleline(name);
                        ui.horizontal(|ui| {
                            ui.add(egui::DragValue::new(h).range(0..=9999).suffix(" h"));
                            ui.add(egui::DragValue::new(m).range(0..=59).suffix(" min"));
                        });
                        if ui.button("Set").clicked() {
                            let r = extras::set_roster_name(&mut sf.data, e, name).and_then(|_| write_uint(&mut sf.data, e.time_off, 4, *h * 3600 + *m * 60));
                            status = Some(r.map_or_else(|e| format!("Error: {e:#}"), |_| "Load-screen entry updated (unsaved)".into()));
                        }
                        ui.end_row();
                    }
                });
                ui.small(if game == Game::Ds3 { "Play time here is what the load screen and the game count from." } else { "DS2 keeps play time only here." });
            });
        }
        if let Some(s) = status {
            self.status = s;
        }
        if let Some(p) = reload {
            let msg = self.status.clone();
            self.load_path(&p);
            self.status = msg;
        }
    }

    fn info(&mut self, ui: &mut egui::Ui) {
        let Some(sf) = &self.save else { return };
        ui.label(format!("{}", sf.path.display()));
        ui.label(format!("{} bytes — {}", sf.data.len(), if sf.is_bnd4 { "BND4 container" } else { "flat file" }));
        if sf.encrypted_regions() > 0 {
            ui.label(format!("PC save: {} entries decrypted for editing; they are re-encrypted on save.", sf.encrypted_regions()));
        }
        egui::Grid::new("regions").striped(true).show(ui, |ui| {
            for h in ["Region", "Start", "Length", "Entropy", "Checksum", "Encryption"] {
                ui.strong(h);
            }
            ui.end_row();
            for r in &sf.regions {
                ui.label(&r.name);
                ui.monospace(format!("0x{:X}", r.start));
                ui.monospace(format!("0x{:X}", r.len));
                ui.label(format!("{:.2}", r.entropy));
                ui.label(r.checksum.map(|c| format!("{c:?} (auto-fixed on save)")).unwrap_or_else(|| "none detected".into()));
                ui.label(r.crypto.as_ref().map(|c| format!("AES-128-CBC ({} key)", c.key_name)).unwrap_or_default());
                ui.end_row();
            }
        });
    }
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        egui::TopBottomPanel::top("top").show(ctx, |ui| self.top_bar(ui));
        egui::TopBottomPanel::bottom("status").show(ctx, |ui| {
            ui.label(&self.status);
        });
        egui::CentralPanel::default().show(ctx, |ui| {
            if let Some(sf) = &self.save {
                for w in sf.warnings() {
                    ui.colored_label(egui::Color32::from_rgb(255, 140, 90), format!("⚠ {w}"));
                }
            } else {
                ui.heading("SoulSave");
                ui.label("Save editor for Dark Souls Remastered, Dark Souls II SotFS, Dark Souls III and Sekiro — decrypted PS4 saves and PC .sl2 files.");
                ui.label("1. Export and decrypt your save with Apollo Save Tool (jailbroken PS4) or Save Wizard.");
                ui.label("2. Open the decrypted file here, pick the game, edit, Save.");
                ui.label("3. Re-encrypt / resign it with the same tool and import it back to the PS4.");
                ui.label("A backup of the original is written next to the file on the first save.");
                return;
            }
            match self.tab {
                Tab::Character => self.character(ui),
                Tab::Inventory => self.inventory(ui),
                Tab::World => self.world(ui),
                Tab::Finder => self.finder(ui),
                Tab::Hex => self.hex(ui),
                Tab::Tools => {
                    egui::ScrollArea::vertical().id_salt("tools").show(ui, |ui| self.tools(ui));
                }
                Tab::Info => self.info(ui),
            }
        });
    }
}

/// Infusion combo + level slider limited to what the item allows.
fn reinforce_picker(ui: &mut egui::Ui, salt: &str, opts: &reinforce::Options, inf: &mut u32, lvl: &mut u32) {
    if !opts.paths.iter().any(|p| p.infusion == *inf) {
        *inf = opts.paths[0].infusion;
    }
    if opts.paths.len() > 1 {
        ui.horizontal(|ui| {
            ui.label("Infusion:");
            let cur = opts.paths.iter().find(|p| p.infusion == *inf).map(|p| p.name.clone()).unwrap_or_default();
            egui::ComboBox::from_id_salt(salt).selected_text(cur).show_ui(ui, |ui| {
                for p in &opts.paths {
                    ui.selectable_value(inf, p.infusion, format!("{}  (max +{})", p.name, p.max));
                }
            });
        });
    }
    let max = opts.paths.iter().find(|p| p.infusion == *inf).map_or(0, |p| p.max);
    *lvl = (*lvl).min(max);
    ui.horizontal(|ui| {
        ui.label("Level:");
        ui.add(egui::Slider::new(lvl, 0..=max).prefix("+"));
    });
    if let Some(n) = opts.note {
        ui.small(n);
    }
}
