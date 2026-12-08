# CFB Selection Visualizer
- quick and dirty program to visualize college football rankings by wins and losses, now in iced rust!
- top 25 is show on the left panel, the selected teams respective schedule is shown on the right
- wins are green, losses are red, and blue means an upcoming ranked game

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
- generates 1, 2, 3 from cfp.csv, ap.csv and schedule.csv (one row per game for the whole season)
```bash
cargo run --bin build_games
```

### How to Run
- simple `cargo run` should do the trick ;)

### Windows Cross Compilation
```bash
cargo build --target x86_64-pc-windows-gnu --release
```
