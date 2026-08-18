use command_register::app;
use dioxus::{
    desktop::{Config, LogicalSize, WindowBuilder},
    prelude::*,
};

fn main() {
    LaunchBuilder::desktop()
        .with_cfg(
            Config::new().with_window(
                WindowBuilder::new()
                    .with_title("Command Register")
                    .with_inner_size(LogicalSize::new(1180.0, 780.0))
                    .with_min_inner_size(LogicalSize::new(860.0, 600.0)),
            ),
        )
        .launch(app::App);
}
