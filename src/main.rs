#![windows_subsystem = "windows"]

use iced::keyboard::key::Named;
use iced::theme::Palette;
use iced::widget::scrollable::{Direction, Scrollbar};
use iced::widget::{Column, button, column, container, row, scrollable, text};
use iced::{
    Background, Border, Color, Element, Event, Font, Length, Padding, Subscription, Task, Theme,
    event, keyboard, window,
};
use std::collections::HashMap;

// ───────────────────────── Colors ─────────────────────────

// Results are shaded by how much the game was worth in Elo (home/away, opponent strength
// and margin all included): pale for a routine win or forgivable loss, deep for a big win
// or a bad loss. VALUE_SCALE Elo points and beyond get the deepest shade.
const WIN_LIGHT: Color = Color::from_rgb(0.62, 0.86, 0.62);
const WIN_DEEP: Color = Color::from_rgb(0.02, 0.30, 0.08);
const LOSS_LIGHT: Color = Color::from_rgb(0.95, 0.62, 0.60);
const LOSS_DEEP: Color = Color::from_rgb(0.42, 0.02, 0.03);
const VALUE_SCALE: f32 = 150.0;
// Upcoming game against a ranked team.
const UPCOMING: Color = Color::from_rgb(0.06, 0.18, 0.34);
const UPCOMING_BORDER: Color = Color::from_rgb(0.18, 0.51, 0.97);

// Right-hand gutter reserved in the sidebar so the scrollbar never covers the buttons.
const SCROLL_GUTTER: f32 = 20.0;

// ───────────────────────── Data model ─────────────────────────

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Outcome {
    Won,
    Lost,
    Upcoming,
}

#[derive(Debug, Clone)]
struct Game {
    opp_slug: String,
    opp_name: String,
    opp_rank: Option<u8>,
    date: String,
    home: bool,
    outcome: Outcome,
    score: String,
    opp_score: String,
    /// Elo points the game was worth: + for a win, - for a loss. None if not played.
    value: Option<f32>,
}

#[derive(Debug, Clone)]
struct Team {
    slug: String,
    name: String,
    rank: u8,
    record: String,
    schedule: Vec<Game>,
}

// ───────────────────────── Embedded data ─────────────────────────
// Produced by `cargo run --bin build_games`, baked into the binary.

const CFP_CSV: &str = include_str!("../data/1-cfp.csv");
const AP_CSV: &str = include_str!("../data/2-ap.csv");
const GAMES_CSV: &str = include_str!("../data/0-games.csv");
const ELO_CSV: &str = include_str!("../data/3-elo.csv");

fn read_csv(data: &str) -> Vec<csv::StringRecord> {
    csv::ReaderBuilder::new()
        .has_headers(true)
        .from_reader(data.as_bytes())
        .records()
        .filter_map(Result::ok)
        .collect()
}

fn load_schedules() -> HashMap<String, Vec<Game>> {
    // 0-games.csv: team,date,site,opp_slug,opp_name,opp_rank,result,score,opp_score
    let mut schedules: HashMap<String, Vec<Game>> = HashMap::new();
    for rec in read_csv(GAMES_CSV) {
        let field = |i: usize| rec.get(i).unwrap_or("").trim();
        let game = Game {
            date: field(1).to_string(),
            home: field(2) != "@",
            opp_slug: field(3).to_string(),
            opp_name: field(4).to_string(),
            opp_rank: field(5).parse().ok(),
            outcome: match field(6) {
                "W" => Outcome::Won,
                "L" => Outcome::Lost,
                _ => Outcome::Upcoming,
            },
            score: field(7).to_string(),
            opp_score: field(8).to_string(),
            value: field(9).parse().ok(),
        };
        schedules
            .entry(field(0).to_string())
            .or_default()
            .push(game);
    }
    schedules
}

/// 1-cfp.csv / 2-ap.csv: rank,slug,name,record
fn load_teams(csv: &str, schedules: &HashMap<String, Vec<Game>>) -> Vec<Team> {
    let mut teams: Vec<Team> = read_csv(csv)
        .iter()
        .filter_map(|rec| {
            let slug = rec.get(1)?.to_string();
            Some(Team {
                rank: rec.get(0)?.trim().parse().ok()?,
                name: rec.get(2)?.to_string(),
                record: rec.get(3).unwrap_or("").to_string(),
                schedule: schedules.get(&slug).cloned().unwrap_or_default(),
                slug,
            })
        })
        .collect();

    teams.sort_by_key(|t| t.rank);
    teams
}

/// 3-elo.csv: rank,slug,name,record,elo for every FBS team -> slug -> (elo rank, rating)
fn load_elo() -> HashMap<String, (u8, u32)> {
    read_csv(ELO_CSV)
        .iter()
        .filter_map(|rec| {
            Some((
                rec.get(1)?.to_string(),
                (rec.get(0)?.trim().parse().ok()?, rec.get(4)?.trim().parse().ok()?),
            ))
        })
        .collect()
}

// ───────────────────────── App ─────────────────────────

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Poll {
    Cfp,
    Ap,
    Elo,
}

impl Poll {
    const ALL: [Poll; 3] = [Poll::Cfp, Poll::Ap, Poll::Elo];
}

struct App {
    ap: Vec<Team>,
    cfp: Vec<Team>,
    elo: Vec<Team>,
    ratings: HashMap<String, (u8, u32)>,
    poll: Poll,
    selected: usize,
}

impl Default for App {
    fn default() -> Self {
        let schedules = load_schedules();
        Self {
            ap: load_teams(AP_CSV, &schedules),
            cfp: load_teams(CFP_CSV, &schedules),
            elo: load_teams(ELO_CSV, &schedules).into_iter().take(25).collect(),
            ratings: load_elo(),
            poll: Poll::Cfp,
            selected: 0, // #1 team
        }
    }
}

#[derive(Debug, Clone)]
enum Message {
    Select(usize),
    SetPoll(Poll),
    CyclePoll(i32), // left/right arrow: move to the previous/next poll
    Step(i32), // up/down arrow: move the selection by this many rows
}

fn rankings_id() -> iced::widget::Id {
    iced::widget::Id::new("rankings")
}

/// Scroll the sidebar so the selected row is roughly in view. Rows are uniform height,
/// so a proportional offset (first row = top, last row = bottom) is close enough.
fn scroll_to_row(index: usize, len: usize) -> Task<Message> {
    let y = if len > 1 {
        index as f32 / (len - 1) as f32
    } else {
        0.0
    };
    iced::widget::operation::snap_to(
        rankings_id(),
        scrollable::RelativeOffset {
            x: None,
            y: Some(y),
        },
    )
}

impl App {
    fn teams(&self) -> &[Team] {
        match self.poll {
            Poll::Ap => &self.ap,
            Poll::Cfp => &self.cfp,
            Poll::Elo => &self.elo,
        }
    }

    /// The team's Elo rating as text, or blank if it has none.
    fn rating(&self, slug: &str) -> String {
        self.ratings
            .get(slug)
            .map(|(_, elo)| elo.to_string())
            .unwrap_or_default()
    }

    fn update(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::Select(i) => {
                self.selected = i;
                Task::none()
            }
            Message::SetPoll(poll) => {
                if self.poll == poll {
                    return Task::none();
                }
                self.poll = poll;
                self.selected = 0;
                scroll_to_row(0, self.teams().len())
            }
            Message::CyclePoll(delta) => {
                let i = Poll::ALL.iter().position(|p| *p == self.poll).unwrap_or(0) as i32;
                let next = (i + delta).clamp(0, Poll::ALL.len() as i32 - 1) as usize;
                self.update(Message::SetPoll(Poll::ALL[next]))
            }
            Message::Step(delta) => {
                let len = self.teams().len();
                if len == 0 {
                    return Task::none();
                }
                self.selected = (self.selected as i32 + delta).clamp(0, len as i32 - 1) as usize;
                scroll_to_row(self.selected, len)
            }
        }
    }

    fn subscription(&self) -> Subscription<Message> {
        event::listen_with(handle_event)
    }

    fn view(&self) -> Element<'_, Message> {
        let teams = self.teams();
        let Some(selected) = teams.get(self.selected) else {
            return container(text("No data yet. Run: cargo run --bin build_games"))
                .center(Length::Fill)
                .into();
        };

        // opponent slug -> the selected team's (latest) game vs them
        let vs: HashMap<&str, &Game> = selected
            .schedule
            .iter()
            .map(|g| (g.opp_slug.as_str(), g))
            .collect();

        // ── Left: top 25 ──
        // Extra right padding leaves a gutter for the scrollbar so it doesn't cover the buttons.
        let mut rankings = Column::new().spacing(4).padding(Padding {
            top: 8.0,
            bottom: 8.0,
            left: 8.0,
            right: SCROLL_GUTTER,
        });
        for (i, team) in teams.iter().enumerate() {
            let is_selected = i == self.selected;
            let tint = if is_selected {
                None
            } else {
                vs.get(team.slug.as_str())
                    .map(|g| result_color(g).unwrap_or(UPCOMING))
            };

            let label = row![
                text(team.rank.to_string()).width(28),
                text(&team.name).width(Length::Fill),
                text(&team.record),
                text(self.rating(&team.slug))
                    .width(40)
                    .align_x(iced::alignment::Horizontal::Right)
                    .color(Color {
                        a: 0.6,
                        ..tint.map_or(Color::WHITE, text_on)
                    }),
            ]
            .spacing(6);

            rankings = rankings.push(
                button(label)
                    .width(Length::Fill)
                    .padding([8, 10])
                    .on_press(Message::Select(i))
                    .style(move |_theme, status| team_button_style(tint, is_selected, status)),
            );
        }

        let poll_button = |label: &'static str, poll: Poll| {
            let active = self.poll == poll;
            button(
                text(label)
                    .width(Length::Fill)
                    .align_x(iced::alignment::Horizontal::Center),
            )
            .width(Length::Fill)
            .padding([8, 10])
            .on_press(Message::SetPoll(poll))
            .style(move |_theme, status| team_button_style(None, active, status))
        };
        // Same horizontal padding as the list so the toggle lines up with the team buttons.
        let toggle = row![
            poll_button("CFP", Poll::Cfp),
            poll_button("AP", Poll::Ap),
            poll_button("ELO", Poll::Elo),
        ]
            .spacing(4)
            .padding(Padding {
                top: 8.0,
                bottom: 8.0,
                left: 8.0,
                right: SCROLL_GUTTER,
            });

        let sidebar = container(column![
            toggle,
            scrollable(rankings)
                .id(rankings_id())
                .direction(Direction::Vertical(
                    Scrollbar::new().width(8).scroller_width(8).margin(4),
                ))
                .height(Length::Fill)
        ])
        .width(360)
        .height(Length::Fill);

        // ── Right: selected team's schedule ──
        let header = column![
            text(format!("#{} {}", selected.rank, selected.name)).size(28),
            text(match self.ratings.get(&selected.slug) {
                Some((rank, elo)) => format!("{}  ·  Elo {elo} (#{rank})", selected.record),
                None => selected.record.clone(),
            })
            .size(16),
        ]
        .spacing(4);

        let mut schedule = Column::new().spacing(6);
        for game in &selected.schedule {
            schedule = schedule.push(game_row(game));
        }

        let content = column![header, scrollable(schedule).height(Length::Fill)]
            .spacing(16)
            .padding(20);

        row![sidebar, content.width(Length::Fill)].into()
    }
}

// ───────────────────────── Widgets ─────────────────────────

/// Shade for a finished game: pale for a routine result, deep for a big one.
fn result_color(game: &Game) -> Option<Color> {
    let (light, deep) = match game.outcome {
        Outcome::Won => (WIN_LIGHT, WIN_DEEP),
        Outcome::Lost => (LOSS_LIGHT, LOSS_DEEP),
        Outcome::Upcoming => return None,
    };
    let t = game
        .value
        .map_or(0.5, |v| (v.abs() / VALUE_SCALE).clamp(0.0, 1.0));
    Some(mix(light, deep, t))
}

fn mix(a: Color, b: Color, t: f32) -> Color {
    Color::from_rgb(
        a.r + (b.r - a.r) * t,
        a.g + (b.g - a.g) * t,
        a.b + (b.b - a.b) * t,
    )
}

/// Black text on pale shades, white on deep ones (and on anything see-through over the
/// black window).
fn text_on(bg: Color) -> Color {
    if bg.a * (0.299 * bg.r + 0.587 * bg.g + 0.114 * bg.b) > 0.5 {
        Color::BLACK
    } else {
        Color::WHITE
    }
}

fn game_row(game: &Game) -> Element<'_, Message> {
    let (background, border) = match result_color(game) {
        Some(c) => (c, c),
        None if game.opp_rank.is_some() => (UPCOMING, UPCOMING_BORDER),
        None => (Color::from_rgba(1.0, 1.0, 1.0, 0.04), Color::TRANSPARENT),
    };

    let opponent = match game.opp_rank {
        Some(r) => format!("#{r} {}", game.opp_name),
        None => game.opp_name.clone(),
    };
    let site = if game.home { "vs" } else { "@" };

    let result = match game.outcome {
        Outcome::Won => format!("W {}–{}", game.score, game.opp_score),
        Outcome::Lost => format!("L {}–{}", game.score, game.opp_score),
        Outcome::Upcoming => String::new(),
    };

    let line = row![
        text(&game.date).width(110),
        text(site).width(24),
        text(opponent).width(Length::Fill),
        text(result),
    ]
    .spacing(8);

    container(line)
        .width(Length::Fill)
        .padding([14, 16])
        .style(move |_theme: &Theme| container::Style {
            background: Some(Background::Color(background)),
            text_color: Some(text_on(background)),
            border: Border {
                color: border,
                width: 1.0,
                radius: 6.0.into(),
            },
            ..Default::default()
        })
        .into()
}

fn team_button_style(tint: Option<Color>, selected: bool, status: button::Status) -> button::Style {
    let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
    let bump = if hovered { 0.15 } else { 0.0 };

    let (background, border_color, border_width) = if selected {
        (
            Color::from_rgba(1.0, 1.0, 1.0, 0.18 + bump),
            Color::WHITE,
            2.0,
        )
    } else if let Some(c) = tint {
        (mix(c, Color::WHITE, bump), c, 1.0)
    } else {
        (
            Color::from_rgba(1.0, 1.0, 1.0, 0.04 + bump),
            Color::TRANSPARENT,
            0.0,
        )
    };

    button::Style {
        background: Some(Background::Color(background)),
        text_color: if selected { Color::WHITE } else { text_on(background) },
        border: Border {
            color: border_color,
            width: border_width,
            radius: 6.0.into(),
        },
        ..Default::default()
    }
}

// ───────────────────────── Entry point ─────────────────────────

/// Up/Down move through the list; Left/Right step through CFP, AP and Elo.
fn handle_event(event: Event, _status: event::Status, _window: window::Id) -> Option<Message> {
    let Event::Keyboard(keyboard::Event::KeyPressed { key, .. }) = event else {
        return None;
    };
    match key.as_ref() {
        keyboard::Key::Named(Named::ArrowUp) => Some(Message::Step(-1)),
        keyboard::Key::Named(Named::ArrowDown) => Some(Message::Step(1)),
        keyboard::Key::Named(Named::ArrowLeft) => Some(Message::CyclePoll(-1)),
        keyboard::Key::Named(Named::ArrowRight) => Some(Message::CyclePoll(1)),
        _ => None,
    }
}

fn black_theme() -> Theme {
    Theme::custom(
        "Black",
        Palette {
            background: Color::BLACK,
            ..Palette::DARK
        },
    )
}

fn main() -> iced::Result {
    iced::application(App::default, App::update, App::view)
        .title("CFB Selection")
        .font(include_bytes!("lexend.ttf").as_slice())
        .default_font(Font::with_name("Lexend"))
        .subscription(App::subscription)
        .theme(|_: &App| black_theme())
        .window_size((1000.0, 1200.0))
        .run()
}
