use std::time::Instant;

#[path = "performance_harness/terminal.rs"]
mod terminal;

fn main() {
    let mut args = std::env::args().skip(1);
    let workload = args.next().unwrap_or_else(|| usage());
    let amount = args
        .next()
        .unwrap_or_else(|| usage())
        .parse::<usize>()
        .unwrap_or_else(|_| usage());
    if args.next().is_some() {
        usage();
    }

    if workload == "checkpoint-contention" {
        // Sixteen is the limit for browser observers of one pane.
        if amount > 16 {
            usage();
        }
        println!("{}", terminal::contention(amount));
        return;
    }

    if amount == 0 {
        usage();
    }

    if workload == "terminal-profile" {
        if !matches!(amount, 8 | 32 | 64) {
            usage();
        }
        println!("{}", terminal::run(amount));
        return;
    }

    let iterations = amount;
    let started = Instant::now();
    let result = match workload.as_str() {
        "runtime-probe" => taarof_app::performance::runtime_probe(iterations),
        "session-restore" => taarof_app::performance::session_restore(iterations),
        _ => usage(),
    };
    let elapsed_ns = started.elapsed().as_nanos();
    println!(
        "{{\"workload\":\"{workload}\",\"fixture\":\"{}\",\"iterations\":{iterations},\"elapsed_ns\":{elapsed_ns},\"checksum\":{},\"source_reads\":{},\"work_units\":{}}}",
        result.fixture, result.checksum, result.source_reads, result.work_units
    );
}

fn usage() -> ! {
    eprintln!("usage: performance_harness <runtime-probe|session-restore> <iterations>\n       performance_harness terminal-profile <8|32|64>\n       performance_harness checkpoint-contention <0-16 readers>");
    std::process::exit(2);
}
