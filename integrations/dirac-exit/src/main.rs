fn main() {
    let root = std::env::args_os()
        .nth(1)
        .expect("supply published replay directory");

    match riskrt_dirac_exit::reconcile(std::path::Path::new(&root)) {
        Ok(csv) => print!("{csv}"),

        Err(e) => {
            eprintln!("REFUSE {e}");
            std::process::exit(2);
        }
    }
}
