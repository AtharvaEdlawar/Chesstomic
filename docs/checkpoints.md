# Project checkpoints

## Checkpoint 1: Keep the project modular — complete

- `main.rs` only starts the application.
- `app.rs` owns the GPUI screen and user interactions.
- `game.rs` owns PGN parsing and the position history.
- `engine.rs` owns the local Stockfish UCI process.
- `cargo check -j 1` passes.

## Checkpoint 2: Review an imported game — complete

- Open a PGN file from the app.
- Parse player names and an optional FEN start position.
- Ignore comments and side variations, and apply the main line with legal chess moves.
- Navigate positions with the controls or by selecting a move in the list.
- Imported move notation remains in SAN.
- The import status and parsing errors appear in the moves panel.
- `examples/sample_game.pgn` is available for a quick manual check.
- A regression test parses the supplied Chess.com game, including castling, `Nbd2`, `Raf1`, and `R1f2`, and checks the resulting board.

## Checkpoint 3: Analyze the full game with local Stockfish — implementation complete

- Select the local engine executable in the app.
- Analyze positions concurrently with a capped pool of persistent Stockfish UCI workers.
- Choose time-per-position (default 500 ms) or fixed depth (default 12, range 4–24).
- Show analysis progress, white-relative evaluation, and up to two candidate moves with their lines.
- Cache the results and update the evaluation bar when navigating between moves.
- Cancel all workers with run-ID protection against stale results.
- Send the starting FEN and move history for repetition-aware analysis.
- Mark checkmate and stalemate without starting Stockfish.
- Paste PGN text from the clipboard without opening a file picker.
- Document the Stockfish workflow and workload comparison in [stockfish-analysis.md](stockfish-analysis.md).

The provided Stockfish directory is on the Windows user PATH. The app also checks the exact executable path at startup. Stockfish's UCI handshake and a depth-12 analysis of the supplied game's final position both returned successfully.

The Windows computer-use bridge was unavailable during this pass, so the app window could not be inspected or clicked here. PGN parsing and engine analysis were verified separately; the in-window interaction still needs a desktop smoke check.

## Current limits

- A PGN file is expected to contain one game.
- Engine analysis defaults to depth 12 and can be changed from the panel.
- Editing the board creates a new line, and pawn promotion defaults to a queen.
