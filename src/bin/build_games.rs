//! Builds the app's data files from CSVs you download by hand.
//!
//!   cargo run --bin build_games            # reads/writes ./data
//!   cargo run --bin build_games -- some/dir
//!
//! Needs, in the data folder:
//!   cfp.csv, ap.csv         the raw Sports Reference poll tables (Wk,Date,Rk,School,Prev,Chng,1st,Conf,This Week)
//!                           where School looks like "Miami (FL) (10-1)"
//!   schedule.csv            every game of the season, one row per game, from
//!                           https://cfbtxt.com/data/
//!                           (game_id,season,week,season_type,date,...,home_team,...,away_team,
//!                            ...,neutral_site,...,completed,home_points,away_points,...)
//!
//! Produces, in the same folder:
//!   1-cfp.csv, 2-ap.csv     rank,slug,name,record
//!   3-games.csv             team,date,site,opp_slug,opp_name,opp_rank,result,score,opp_score
//!
//! Slugs are generated from the school name ("Texas A&M" -> "texas-am").
//! Every team in either poll gets its games pulled from schedule.csv, so a team in both is
//! written once. Opponent ranks are the opponent's current CFP rank, else its AP rank.

use std::env;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

struct Team {
    rank: u8,
    slug: String,
    name: String,
    record: String,
}

/// Schedule slug -> the slug we generate from the poll name.
/// Used to match "Miami" in schedule.csv back to the poll team "Miami (FL)".
/// Add a line here whenever a poll name and the schedule disagree.
const ALIASES: &[(&str, &str)] = &[("miami", "miami-fl")];

/// "Texas A&M" -> "texas-am", "Miami (FL)" -> "miami-fl", "Ohio State" -> "ohio-state"
fn slugify(name: &str) -> String {
    let mut out = String::new();
    for c in name
        .chars()
        .filter(|c| !matches!(c, '&' | '\'' | '’' | '.'))
    {
        if c.is_alphanumeric() {
            out.extend(c.to_lowercase());
        } else if !out.is_empty() && !out.ends_with('-') {
            out.push('-');
        }
    }
    out.trim_end_matches('-').to_string()
}

/// "Miami (FL) (10-1)" -> ("Miami (FL)", "10-1"). "Miami (FL)" alone -> ("Miami (FL)", "").
fn split_record(raw: &str) -> (String, String) {
    let raw = raw.trim();
    if raw.ends_with(')')
        && let Some(open) = raw.rfind('(')
    {
        let inner = &raw[open + 1..raw.len() - 1];
        if !inner.is_empty() && inner.chars().all(|c| c.is_ascii_digit() || c == '-') {
            return (raw[..open].trim().to_string(), inner.to_string());
        }
    }
    (raw.to_string(), String::new())
}

struct Game {
    date: String,
    home: String,
    away: String,
    neutral: bool,
    completed: bool,
    home_pts: String,
    away_pts: String,
}

/// "2026-09-05" -> "Sep 5 2026". Anything else is passed through unchanged.
fn format_date(iso: &str) -> String {
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let mut parts = iso.splitn(3, '-').map(|p| p.parse::<usize>().ok());
    match (parts.next().flatten(), parts.next().flatten(), parts.next().flatten()) {
        (Some(y), Some(m @ 1..=12), Some(d)) => format!("{} {d} {y}", MONTHS[m - 1]),
        _ => iso.to_string(),
    }
}

/// Reads schedule.csv by column name, sorted by kickoff time.
fn read_schedule(path: &Path) -> Result<Vec<Game>, String> {
    let mut reader = csv::ReaderBuilder::new()
        .has_headers(true)
        .flexible(true)
        .from_path(path)
        .map_err(|e| format!("{}: {e}", path.display()))?;

    let headers = reader
        .headers()
        .map_err(|e| format!("{}: {e}", path.display()))?
        .clone();
    let col = |name: &str| -> Result<usize, String> {
        headers
            .iter()
            .position(|h| h.trim().eq_ignore_ascii_case(name))
            .ok_or_else(|| format!("{}: no \"{name}\" column", path.display()))
    };
    let date = col("date")?;
    let kickoff = col("start_time_utc")?;
    let home = col("home_team")?;
    let away = col("away_team")?;
    let neutral = col("neutral_site")?;
    let completed = col("completed")?;
    let home_pts = col("home_points")?;
    let away_pts = col("away_points")?;

    let mut rows: Vec<(String, Game)> = Vec::new();
    for rec in reader.records().filter_map(Result::ok) {
        let field = |i: usize| rec.get(i).unwrap_or("").trim().to_string();
        let flag = |i: usize| field(i).eq_ignore_ascii_case("true");
        let game = Game {
            date: format_date(&field(date)),
            home: field(home),
            away: field(away),
            neutral: flag(neutral),
            completed: flag(completed),
            home_pts: field(home_pts),
            away_pts: field(away_pts),
        };
        if game.home.is_empty() || game.away.is_empty() {
            continue;
        }
        rows.push((field(kickoff), game));
    }
    rows.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(rows.into_iter().map(|(_, g)| g).collect())
}

/// Reads a raw poll table, using the "Rk" and "School" columns.
fn read_poll(path: &Path) -> Result<Vec<Team>, String> {
    let mut reader = csv::ReaderBuilder::new()
        .has_headers(true)
        .flexible(true)
        .from_path(path)
        .map_err(|e| format!("{}: {e}", path.display()))?;

    let headers = reader
        .headers()
        .map_err(|e| format!("{}: {e}", path.display()))?
        .clone();
    let col = |name: &str| -> Result<usize, String> {
        headers
            .iter()
            .position(|h| h.trim().eq_ignore_ascii_case(name))
            .ok_or_else(|| format!("{}: no \"{name}\" column", path.display()))
    };
    let rk_col = col("Rk")?;
    let school_col = col("School")?;

    let mut teams = Vec::new();
    for rec in reader.records().filter_map(Result::ok) {
        let Some(rank) = rec.get(rk_col).and_then(|r| r.trim().parse::<u8>().ok()) else {
            continue;
        };
        let (name, record) = split_record(rec.get(school_col).unwrap_or(""));
        if name.is_empty() {
            continue;
        }
        if record.is_empty() {
            eprintln!("warning: {}: no record found for {name}", path.display());
        }
        teams.push(Team {
            rank,
            slug: slugify(&name),
            name,
            record,
        });
    }
    teams.sort_by_key(|t| t.rank);
    Ok(teams)
}

fn write_poll(path: &Path, teams: &[Team]) -> Result<(), String> {
    let mut writer =
        csv::Writer::from_path(path).map_err(|e| format!("{}: {e}", path.display()))?;
    writer
        .write_record(["rank", "slug", "name", "record"])
        .map_err(|e| e.to_string())?;
    for t in teams {
        writer
            .write_record([&t.rank.to_string(), &t.slug, &t.name, &t.record])
            .map_err(|e| e.to_string())?;
    }
    writer.flush().map_err(|e| e.to_string())?;
    println!("Wrote {} teams to {}", teams.len(), path.display());
    Ok(())
}

fn run() -> Result<(), String> {
    let dir = env::args()
        .nth(1)
        .map(PathBuf::from)
        .unwrap_or_else(|| "data".into());

    // Raw polls in, clean polls out
    let cfp = read_poll(&dir.join("cfp.csv"))?;
    let ap = read_poll(&dir.join("ap.csv"))?;
    write_poll(&dir.join("1-cfp.csv"), &cfp)?;
    write_poll(&dir.join("2-ap.csv"), &ap)?;

    // Ranked teams from both polls, de-duplicated
    let mut teams: Vec<&Team> = Vec::new();
    for team in cfp.iter().chain(ap.iter()) {
        if !teams.iter().any(|t| t.slug == team.slug) {
            teams.push(team);
        }
    }
    if teams.is_empty() {
        return Err(format!(
            "no teams found in {}/cfp.csv or ap.csv",
            dir.display()
        ));
    }

    // Schedule names ("Miami", "Ole Miss", "BYU") -> the slugs the app uses.
    let resolve = |name: &str| {
        let key = slugify(name);
        ALIASES
            .iter()
            .find(|(theirs, _)| *theirs == key)
            .map(|(_, ours)| ours.to_string())
            .unwrap_or(key)
    };

    // Opponent rank: current CFP rank, falling back to AP.
    let rank_of = |slug: &str| {
        cfp.iter()
            .chain(ap.iter())
            .find(|t| t.slug == slug)
            .map(|t| t.rank.to_string())
            .unwrap_or_default()
    };

    let games = read_schedule(&dir.join("schedule.csv"))?;

    let games_path = dir.join("3-games.csv");
    let mut writer = csv::Writer::from_path(&games_path)
        .map_err(|e| format!("{}: {e}", games_path.display()))?;
    writer
        .write_record([
            "team",
            "date",
            "site",
            "opp_slug",
            "opp_name",
            "opp_rank",
            "result",
            "score",
            "opp_score",
        ])
        .map_err(|e| e.to_string())?;

    let mut missing: Vec<String> = Vec::new();
    let mut total = 0;

    for team in &teams {
        let mut count = 0;
        for g in &games {
            // Each game is listed once; view it from whichever side is this team.
            let (opp, site, pts, opp_pts) = if resolve(&g.home) == team.slug {
                (&g.away, if g.neutral { "N" } else { "" }, &g.home_pts, &g.away_pts)
            } else if resolve(&g.away) == team.slug {
                (&g.home, if g.neutral { "N" } else { "@" }, &g.away_pts, &g.home_pts)
            } else {
                continue;
            };

            let (result, pts, opp_pts) = match (pts.parse::<u32>(), opp_pts.parse::<u32>()) {
                (Ok(a), Ok(b)) if g.completed => {
                    (if a > b { "W" } else { "L" }, pts.as_str(), opp_pts.as_str())
                }
                _ => ("", "", ""),
            };

            let opp_slug = resolve(opp);
            writer
                .write_record([
                    team.slug.as_str(),
                    &g.date,
                    site,
                    &opp_slug,
                    opp,
                    &rank_of(&opp_slug),
                    result,
                    pts,
                    opp_pts,
                ])
                .map_err(|e| e.to_string())?;
            count += 1;
        }

        if count == 0 {
            missing.push(format!("{} ({})", team.name, team.slug));
        }
        println!("{:<24} {count:>2} games", team.name);
        total += count;
    }
    writer.flush().map_err(|e| e.to_string())?;

    println!("\nWrote {total} games to {}", games_path.display());
    if !missing.is_empty() {
        println!("\nNo games in schedule.csv for {} team(s):", missing.len());
        for m in &missing {
            println!("  {m}");
        }
    }
    Ok(())
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}
