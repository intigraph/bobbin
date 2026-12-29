//! Keep untested entry points visible when adding tools, commands or routes.
//! Inventory membership alone does not establish that an endpoint filters rows.
use clap::CommandFactory;

fn commands(command: &clap::Command, prefix: &str, entries: &mut Vec<String>) {
    for sub in command.get_subcommands() {
        let name = format!("{prefix} {}", sub.get_name());
        commands(sub, &name, entries);
        entries.push(name);
    }
}

#[test]
fn access_inventory_matches_registered_interfaces() {
    let mut entries = Vec::new();
    commands(&crate::cli::Cli::command(), "cli", &mut entries);
    for tool in super::server::BobbinMcpServer::advertised_tools() {
        entries.push(format!("mcp {}", tool.name));
    }

    // Axum does not expose its route table. Read every literal registration,
    // including chained methods and separate handlers on the same path.
    let routes = include_str!("../http/handlers/mod.rs");
    let registration =
        regex::Regex::new(r#"\.route\(\s*"([^"]+)"\s*,\s*((?:\.?\w+\([^)]*\)\s*)+),?\s*\)"#)
            .unwrap();
    let method = regex::Regex::new(r"(\w+)\(").unwrap();
    assert_eq!(
        registration.find_iter(routes).count(),
        routes.matches(".route(").count(),
        "update the inventory parser for a new route declaration"
    );
    for route in registration.captures_iter(routes) {
        for verb in method.captures_iter(&route[2]) {
            entries.push(format!("http {} {}", verb[1].to_uppercase(), &route[1]));
        }
    }
    entries.sort();
    let expected = include_str!("access_inventory.txt")
        .lines()
        .filter(|name| cfg!(feature = "knowledge") || *name != "cli feedback review-due")
        .collect::<Vec<_>>();
    assert_eq!(entries, expected);
}
