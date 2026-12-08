# CFB Selection Visualizer
- quick and dirty program to visualize college football rankings by wins and losses, now in iced rust!
- top 25 is show on the left panel, the selected teams respective schedule is shown on the right
- wins are green, losses are red, and blue means an upcoming ranked game
- the deeper the shade, the bigger the result: a dark green is a big win (strong opponent, on the road, by a lot), a dark red is a bad loss (weak opponent, at home, by a lot); pale means routine. Shading is the Elo points the game was worth, so home/away, opponent strength and margin all count
- toggle between the CFP poll, the AP poll, and an Elo top 25 computed from every FBS game (left/right arrows)

### Elo
- every team starts at 1500; home field is worth 55 points, and margin of victory scales each result (log of the margin, damped for blowouts by heavy favorites)
- each game is scored against both teams' *end-of-season* ratings, solved until stable, so beating a team that turned out good counts in full no matter when you played them, and strength flows across conferences through non-conference games
- FCS opponents are pooled into one "FCS" team

### Demo
![Demo](examples/demo.png)

### Data Source
- Schedule (`schedule.csv`) is from [cfbtxt](https://cfbtxt.com/data/)
- Polls (`cfp.csv`, `ap.csv`) are from [Sports Reference](https://www.sports-reference.com/cfb)
```
https://cfbtxt.com/data/
https://www.sports-reference.com/cfb/years/2026-polls.html
```

### Data Parsing
- generates 0 (games), 1 (CFP), 2 (AP), 3 (Elo) from cfp.csv, ap.csv and schedule.csv (one row per game for the whole season)
```bash
cargo run --bin build_games
```

### How to Run
- simple `cargo run` should do the trick ;)

### Windows Cross Compilation
```bash
cargo build --target x86_64-pc-windows-gnu --release
```
