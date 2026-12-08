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
//!   3-games.csv             team,date,site,opp_slug,opp_name,opp_rank,result,score,opp_score,value
//!                           (value: Elo points the game was worth, + for a win, - for a loss)
//!   4-elo.csv               rank,slug,name,record,elo  (every FBS team, best first)
//!
//! Slugs are generated from the school name ("Texas A&M" -> "texas-am").
//! Every team in either poll or the Elo top 25 gets its games pulled from schedule.csv, so
//! a team in several is written once. Opponent ranks are the opponent's current CFP rank, else its AP rank.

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
    home_conf: String,
    away_conf: String,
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
    let home_conf = col("home_conference")?;
    let away_conf = col("away_conference")?;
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
            home_conf: field(home_conf),
            away_conf: field(away_conf),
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

// ───────────────────────── Elo ─────────────────────────
//
// Every team starts the season at ELO_BASE. A game moves the two teams by
//     K * mov(margin) * (actual - expected)
// where `expected` uses the rating gap plus HOME_EDGE for the home side (none at neutral
// sites) and `mov` grows with the log of the margin (538's formula, which also damps
// blowouts by heavy favorites so they don't snowball).
//
// Plain Elo applies those updates in date order, so a September win counts against
// whatever the opponent's rating was in September — usually still ~1500. To let what we
// learned later flow back into earlier games, every game is instead scored against both
// teams' *end-of-season* ratings, and we iterate until the ratings stop moving:
//     rating = ELO_BASE + sum over games of K * mov * (actual - expected(final ratings))
// The fixed point is a Bradley-Terry fit (margin-weighted) with a pull toward ELO_BASE
// whose strength is set by K. Order no longer matters, and beating a team that went on to
// be good is worth what it should be, across conferences.

const ELO_BASE: f64 = 1500.0;
const ELO_K: f64 = 100.0; // also the pull toward ELO_BASE: bigger = more spread
const HOME_EDGE: f64 = 55.0; // ~2.5 points
const FCS_SLUG: &str = "fcs";

/// FBS conferences in schedule.csv. Every other team is FCS: those play mostly games we
/// can't see, so they're pooled into one "FCS" team that gets an honest rating from
/// its many games against FBS teams instead of sitting at the baseline.
const FBS_CONFS: &[&str] = &[
    "AAC", "ACC", "B10", "B12", "CUSA", "IND", "MAC", "MWC", "P12", "SEC", "SUN",
];

fn expected(diff: f64) -> f64 {
    1.0 / (1.0 + 10f64.powf(-diff / 400.0))
}

/// Margin-of-victory multiplier. `winner_diff` is the winner's rating edge (with home edge).
fn mov_mult(margin: f64, winner_diff: f64) -> f64 {
    (margin.abs() + 1.0).ln() * 2.2 / (winner_diff * 0.001 + 2.2).max(1.0)
}

/// One game from one team's side, at the given ratings. `diff` is that team's rating minus
/// the opponent's, plus HOME_EDGE at home / minus it on the road; `margin` is its points
/// minus the opponent's. Returns (rating points the game is worth to the team, how fast
/// that changes with the team's own rating). Positive for a win, negative for a loss:
/// the size is how good a win or how bad a loss it was.
fn game_terms(diff: f64, margin: f64) -> (f64, f64) {
    let (actual, winner_diff) = if margin > 0.0 { (1.0, diff) } else { (0.0, -diff) };
    let mult = ELO_K * mov_mult(margin, winner_diff);
    let e = expected(diff);
    let slope = mult * e * (1.0 - e) * std::f64::consts::LN_10 / 400.0;
    (mult * (actual - e), slope)
}

struct EloTeam {
    slug: String,
    name: String,
    rating: f64,
    wins: u32,
    losses: u32,
}

/// Rates every FBS team from all completed games. Sorted best first, plus the pooled
/// FCS rating.
fn elo_ratings(games: &[Game], resolve: &dyn Fn(&str) -> String) -> (Vec<EloTeam>, f64) {
    let mut index: Vec<String> = Vec::new(); // slug per node
    let mut names: Vec<String> = Vec::new();
    let mut node = |name: &str, conf: &str| -> usize {
        let (slug, name) = if FBS_CONFS.contains(&conf) {
            (resolve(name), name.to_string())
        } else {
            (FCS_SLUG.to_string(), "FCS".to_string())
        };
        index.iter().position(|s| *s == slug).unwrap_or_else(|| {
            index.push(slug);
            names.push(name);
            index.len() - 1
        })
    };

    // (home, away, home edge, home margin)
    let mut played: Vec<(usize, usize, f64, f64)> = Vec::new();
    for g in games.iter().filter(|g| g.completed) {
        let (Ok(hp), Ok(ap)) = (g.home_pts.parse::<f64>(), g.away_pts.parse::<f64>()) else {
            continue;
        };
        if hp == ap {
            continue;
        }
        let h = node(&g.home, &g.home_conf);
        let a = node(&g.away, &g.away_conf);
        if h == a {
            continue; // FCS vs FCS
        }
        let edge = if g.neutral { 0.0 } else { HOME_EDGE };
        played.push((h, a, edge, hp - ap));
    }

    let n = index.len();
    let mut rating = vec![ELO_BASE; n];
    let mut converged = false;
    for _ in 0..1000 {
        // Solve rating - ELO_BASE - sum(K * mov * (actual - expected)) = 0 for every team.
        // Each step is a per-team Newton step: the residual divided by how fast it
        // changes with the team's own rating.
        let mut residual: Vec<f64> = rating.iter().map(|r| r - ELO_BASE).collect();
        let mut slope = vec![1.0; n];
        for &(h, a, edge, margin) in &played {
            let (delta, d) = game_terms(rating[h] - rating[a] + edge, margin);
            residual[h] -= delta;
            residual[a] += delta;
            slope[h] += d;
            slope[a] += d;
        }
        let mut moved: f64 = 0.0;
        for i in 0..n {
            let step = residual[i] / slope[i];
            moved = moved.max(step.abs());
            rating[i] -= step;
        }
        if moved < 0.01 {
            converged = true;
            break;
        }
    }
    if !converged {
        eprintln!("warning: Elo ratings did not converge; lower ELO_K");
    }

    let mut teams: Vec<EloTeam> = (0..n)
        .filter(|&i| index[i] != FCS_SLUG)
        .map(|i| EloTeam {
            slug: index[i].clone(),
            name: names[i].clone(),
            rating: rating[i],
            wins: 0,
            losses: 0,
        })
        .collect();
    for &(h, a, _, margin) in &played {
        let (winner, loser) = if margin > 0.0 { (h, a) } else { (a, h) };
        if let Some(t) = teams.iter_mut().find(|t| t.slug == index[winner]) {
            t.wins += 1;
        }
        if let Some(t) = teams.iter_mut().find(|t| t.slug == index[loser]) {
            t.losses += 1;
        }
    }
    teams.sort_by(|a, b| b.rating.total_cmp(&a.rating));
    let fcs = index
        .iter()
        .position(|s| s == FCS_SLUG)
        .map_or(ELO_BASE, |i| rating[i]);
    (teams, fcs)
}

/// rank,slug,name,record,elo — every FBS team, best first.
fn write_elo(path: &Path, teams: &[Team], elo: &[EloTeam]) -> Result<(), String> {
    let mut writer =
        csv::Writer::from_path(path).map_err(|e| format!("{}: {e}", path.display()))?;
    writer
        .write_record(["rank", "slug", "name", "record", "elo"])
        .map_err(|e| e.to_string())?;
    for (t, e) in teams.iter().zip(elo) {
        writer
            .write_record([
                &t.rank.to_string(),
                &t.slug,
                &t.name,
                &t.record,
                &format!("{:.0}", e.rating),
            ])
            .map_err(|e| e.to_string())?;
    }
    writer.flush().map_err(|e| e.to_string())?;
    println!("Wrote {} Elo ratings to {}", teams.len(), path.display());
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

    // Schedule names ("Miami", "Ole Miss", "BYU") -> the slugs the app uses.
    let resolve = |name: &str| {
        let key = slugify(name);
        ALIASES
            .iter()
            .find(|(theirs, _)| *theirs == key)
            .map(|(_, ours)| ours.to_string())
            .unwrap_or(key)
    };

    let games = read_schedule(&dir.join("schedule.csv"))?;

    // Elo for every FBS team; poll names win over schedule names ("Miami (FL)" vs "Miami").
    let (elo, fcs_rating) = elo_ratings(&games, &resolve);
    // Final rating of a schedule team, FCS teams sharing the pooled rating.
    let rating_of = |name: &str, conf: &str| {
        if !FBS_CONFS.contains(&conf) {
            return fcs_rating;
        }
        let slug = resolve(name);
        elo.iter().find(|e| e.slug == slug).map_or(ELO_BASE, |e| e.rating)
    };
    let elo_poll: Vec<Team> = elo
        .iter()
        .enumerate()
        .map(|(i, e)| Team {
            rank: (i + 1).min(255) as u8,
            slug: e.slug.clone(),
            name: cfp
                .iter()
                .chain(ap.iter())
                .find(|t| t.slug == e.slug)
                .map_or_else(|| e.name.clone(), |t| t.name.clone()),
            record: format!("{}-{}", e.wins, e.losses),
        })
        .collect();
    write_elo(&dir.join("4-elo.csv"), &elo_poll, &elo)?;

    // Teams whose schedules the app shows: both polls plus the Elo top 25, de-duplicated
    let mut teams: Vec<&Team> = Vec::new();
    for team in cfp.iter().chain(ap.iter()).chain(elo_poll.iter().take(25)) {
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

    // Opponent rank: current CFP rank, falling back to AP.
    let rank_of = |slug: &str| {
        cfp.iter()
            .chain(ap.iter())
            .find(|t| t.slug == slug)
            .map(|t| t.rank.to_string())
            .unwrap_or_default()
    };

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
            "value",
        ])
        .map_err(|e| e.to_string())?;

    let mut missing: Vec<String> = Vec::new();
    let mut total = 0;

    for team in &teams {
        let mut count = 0;
        for g in &games {
            // Each game is listed once; view it from whichever side is this team.
            let edge = if g.neutral { 0.0 } else { HOME_EDGE };
            let (opp, site, pts, opp_pts, diff) = if resolve(&g.home) == team.slug {
                let diff = rating_of(&g.home, &g.home_conf) - rating_of(&g.away, &g.away_conf);
                let site = if g.neutral { "N" } else { "" };
                (&g.away, site, &g.home_pts, &g.away_pts, diff + edge)
            } else if resolve(&g.away) == team.slug {
                let diff = rating_of(&g.away, &g.away_conf) - rating_of(&g.home, &g.home_conf);
                let site = if g.neutral { "N" } else { "@" };
                (&g.home, site, &g.away_pts, &g.home_pts, diff - edge)
            } else {
                continue;
            };

            // value: Elo points the game was worth at final ratings (see game_terms)
            let (result, pts, opp_pts, value) = match (pts.parse::<u32>(), opp_pts.parse::<u32>())
            {
                (Ok(a), Ok(b)) if g.completed && a != b => {
                    let (value, _) = game_terms(diff, a as f64 - b as f64);
                    let result = if a > b { "W" } else { "L" };
                    (result, pts.as_str(), opp_pts.as_str(), format!("{value:.1}"))
                }
                _ => ("", "", "", String::new()),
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
                    &value,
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
