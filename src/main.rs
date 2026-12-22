mod additem;
mod cli;
mod container;
mod ds1char;
mod ds1world;
mod extras;
mod games;
mod gui;
mod inventory;
mod items;
mod reinforce;
mod scan;
mod world;

fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.is_empty() {
        gui::run(None)
    } else if args.len() == 1 && std::path::Path::new(&args[0]).is_file() {
        gui::run(Some(std::path::PathBuf::from(&args[0])))
    } else {
        cli::run(&args)
    }
}
