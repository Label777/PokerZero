//! Shows a trained strategy: the header, a preflop table, or one decision.

use pz_abstraction::util::Args;
use pz_engine::Card;
use pz_holdem::metrics::{classes, name, show};
use pz_holdem::{checkpoint, HoldemCards, Strategy};

fn main() {
    if let Err(e) = run() {
        eprintln!("error: {e}");
        std::process::exit(1);
    }
}

fn run() -> Result<(), Box<dyn std::error::Error>> {
    let a = Args::parse(&["file", "tables", "line", "hole", "board"])?;
    let file = a.text("file").ok_or("--file CHECKPOINT is required")?;
    let h = checkpoint::peek(file.as_ref())?;
    println!("{h:#?}");
    if h.code != checkpoint::CODE {
        println!("written by another version of the code");
    }
    let Some(tables) = a.text("tables") else {
        println!("give --tables DIR to see the strategy");
        return Ok(());
    };
    let s = Strategy::load(file.as_ref(), HoldemCards::load(tables.as_ref())?)?;
    let bb = s.header.setup.big_blind;

    let mut node = 0;
    for word in a.text("line").unwrap_or("").split_whitespace() {
        let names: Vec<String> = s.tree.actions(node).iter().map(|&x| name(x, bb)).collect();
        let i = names.iter().position(|n| n == word).ok_or(format!(
            "{word:?} is not possible here: {}",
            names.join(" ")
        ))?;
        node = s.tree.child(node, i).expect("listed action");
    }
    let open = Card::parse_many(a.text("board").unwrap_or(""))?;
    if let Some(hole) = a.text("hole") {
        let hole: [Card; 2] = Card::parse_many(hole)?
            .try_into()
            .map_err(|_| "--hole needs two cards")?;
        println!("{}", show(&s.decide(node, hole, &open)?, bb));
        return Ok(());
    }
    for (hole, _) in classes() {
        let suited = if hole[0].rank() == hole[1].rank() {
            ' '
        } else if hole[0].suit() == hole[1].suit() {
            's'
        } else {
            'o'
        };
        let ranks: String = hole
            .iter()
            .filter_map(|c| c.to_string().chars().next())
            .collect();
        println!(
            "{ranks}{suited} {}",
            show(&s.decide(node, hole, &open)?, bb)
        );
    }
    Ok(())
}
