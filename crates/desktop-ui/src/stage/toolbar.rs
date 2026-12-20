use super::*;

impl Stage {
    fn tool(&mut self, ui: &mut Ui<'_>, label: &str, icon: Icon, enabled: bool) -> bool {
        let response = ui
            .button(label)
            .icon(icon)
            .icon_only()
            .tooltip(label)
            .small()
            .ghost()
            .disabled(!enabled)
            .response();
        self.hint_action(ui, response)
    }
}

impl Workbench {
    pub(super) fn toolbar(&mut self, ui: &mut Ui<'_>) {
        ui.row()
            .w_fill()
            .h(46)
            .items_center()
            .px(10)
            .gap(5)
            .children(|ui| {
                let editable = self.state.preview.is_none();
                self.pointer_controls(ui, editable);
                if self.stage.tool(ui, "新建画板", Icon::Plus, editable) {
                    self.change(ui, Action::Artboard);
                }
                if self.stage.tool(
                    ui,
                    "添加文字",
                    Icon::Type,
                    editable && !self.state.scene.empty(),
                ) {
                    self.begin_text();
                }
                if self
                    .stage
                    .tool(ui, "撤销", Icon::Undo, editable && self.state.can_undo)
                {
                    self.send(ui, Command::Undo);
                }
                if self
                    .stage
                    .tool(ui, "重做", Icon::Redo, editable && self.state.can_redo)
                {
                    self.send(ui, Command::Redo);
                }
                ui.spacer();
                self.zoom_controls(ui);
            });
    }

    fn pointer_controls(&mut self, ui: &mut Ui<'_>, editable: bool) {
        let mut select = !self.canvas.hand && !self.canvas.pointing;
        let response = ui
            .toggle(&mut select, "选择")
            .icon(Icon::Navigation)
            .small()
            .icon_only()
            .tooltip("选择")
            .response();
        if self.stage.hint_action(ui, response) {
            self.canvas.hand = false;
            self.canvas.pointing = false;
        }
        let response = ui
            .toggle(&mut self.canvas.hand, "抓手")
            .icon(Icon::Move)
            .small()
            .icon_only()
            .tooltip("抓手 · 按住空格拖动")
            .response();
        if self.stage.hint_action(ui, response) {
            self.canvas.pointing = false;
        }
        let response = ui
            .toggle(&mut self.canvas.pointing, "圈定")
            .icon(Icon::Crop)
            .small()
            .icon_only()
            .tooltip("圈定区域")
            .disabled(!editable)
            .response();
        if self.stage.hint_action(ui, response) {
            self.canvas.hand = false;
        }
    }

    fn zoom_controls(&mut self, ui: &mut Ui<'_>) {
        let center = self
            .stage
            .frame
            .as_ref()
            .map_or((0., 0.), |f| (f.area.width / 2., f.area.height / 2.));
        if self.stage.tool(ui, "缩小画布", Icon::Minus, true) {
            self.stage.navigation.zoom(center, 0.8);
        }
        let response = ui
            .button(format!("{:.0}%", self.canvas.view.zoom * 100.))
            .tooltip("适应窗口")
            .small()
            .ghost()
            .response();
        if self.stage.hint_action(ui, response) {
            self.fit();
        }
        if self.stage.tool(ui, "放大画布", Icon::Plus, true) {
            self.stage.navigation.zoom(center, 1.25);
        }
    }
}
