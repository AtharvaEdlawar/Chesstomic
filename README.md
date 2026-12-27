# Chesstomic ♟️

A native chess game review app built with Rust and GPUI. Game files and engine analysis stay local.

## Run

From this folder:

```powershell
cargo run
```

Use **Open PGN** to load a `.pgn` file, or copy PGN text and choose **Paste PGN**. [examples/sample_game.pgn](examples/sample_game.pgn) is included for a quick import and navigation check.

Select a move in the move list or use the navigation buttons. The app detects the Stockfish executable supplied for this machine; **Choose engine** is available if you want a different binary.

Game review defaults to a 500 ms search per position; switch to depth mode for depths 4–24 (default 12). **Analyze game** searches every position with up to eight parallel Stockfish workers and requests up to two candidate moves.

You can cancel a run; completed positions remain cached, and stale results are ignored. The evaluation bar follows the selected position, including checkmate and stalemate.

The PGN reader uses the main line, honors a `[FEN "..."]` starting position, and skips comments and side variations. It expects one game per file. The move list keeps the original SAN notation.

Drag a piece to a destination square or click a piece and then its destination to make a legal move; promotion currently defaults to a queen.

Board pieces use the supplied SVG artwork in `pieces/`; those files are embedded into the app at build time.

## Structure

```text
src/
  main.rs   GPUI application entry point
  app.rs    Review screen, controls, and UI state
  game.rs   PGN parsing, chess positions, and move history
  engine.rs Stockfish UCI process and analysis parsing

pieces/
  wK.svg through wP.svg   White piece artwork used on the board
  bK.svg through bP.svg   Black piece artwork used on the board
```


---

*Chesstomic is still under development. Even Stockfish can't analyse how long it'll take to finish.*