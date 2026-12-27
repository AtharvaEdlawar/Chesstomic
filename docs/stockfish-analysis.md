# How RustChess analyzes a game with Stockfish

This document describes the analysis path in the app as it works today. It should make it easier to compare RustChess with another chess program and spot differences in the work each program asks Stockfish to do.

## What we are trying to achieve

The goal is to analyze a whole imported game once, then let the user move through it without starting a new engine search at every ply. For every position, RustChess stores:

- Stockfish's evaluation from White's point of view.
- Up to two candidate moves (MultiPV 2), their evaluations, and their principal variations.
- The completed search depth reported by Stockfish.

The review panel displays the saved result for the selected position. The evaluation bar uses the saved score to show which side is favored. Navigation should only read cached results; it should not launch Stockfish again.

## What happens when "Analyze game" is clicked

1. The app copies the parsed game's position list. Position zero is the initial position (or the PGN's `[FEN]` position); each following entry is the board after one ply.
2. It starts a background analysis task so the GPUI window can keep responding.
3. It starts up to eight Stockfish worker processes. The cap is the smaller of eight, the machine's reported available parallelism, and the number of positions.
4. Each worker opens a UCI session and sends these settings:

   ```text
   uci
   setoption name Threads value 1
   setoption name Hash value 32
   setoption name MultiPV value 2
   isready
   ```

   `Hash` is in MB. Each worker is single-threaded because several independent workers analyze different positions at the same time.

5. Workers take position indexes from a shared counter. For each assigned board, a worker sends the starting position plus every UCI move up to that ply:

   ```text
   position fen <starting FEN> moves <UCI moves so far>
   go movetime 500
   ```

   The UI can instead use a fixed depth (`go depth`) from 4 through 24, default 12. Time mode defaults to 500 ms per position. A worker waits for Stockfish's `bestmove` line before it takes another position. The same worker process is reused for its later positions, so the engine startup handshake is not repeated for every board. Supplying the move history lets Stockfish account for repetitions.

6. Before searching, RustChess checks whether a position has any legal moves. Checkmate and stalemate are cached immediately without starting a search. Checkmate is labeled with the winner; stalemate is labeled as a draw. The evaluation bar goes to the winner's side for checkmate and stays centered for stalemate.
7. Stockfish emits `info` lines while searching. With MultiPV 2, the final search output can have one or two candidate lines identified by `multipv 1` and `multipv 2`; each line includes a score and `pv` (principal variation). RustChess keeps the latest score and PV for the available ranks and uses the first move of the PV as the suggested move. Terminal positions have no candidate lines.
8. Stockfish scores are relative to the side to move. RustChess negates the score when Black is to move so saved scores always use White's point of view. Centipawn scores are shown as pawns; mate scores are shown as `M<n>` or `-M<n>`.
9. Completed results are sent back with their original position index and run ID. That index matters because workers finish out of order. The UI ignores updates whose run ID is no longer active.
10. When all workers finish, the app keeps the result vector for the game. Moving through the game reads from this vector and updates the evaluation bar.

## Cancellation and run IDs

Every analysis has a unique run ID. Progress and completion messages carry that ID; the app applies them only while it is still the active run. Changing the search limit invalidates the old ID and clears the complete cache.

Cancel invalidates the active ID immediately and sets a shared cancellation flag. Each worker checks the flag while waiting for Stockfish output. It kills and waits for its own Stockfish child, then joins its output reader thread. This stops all workers and prevents an old run from repopulating the cache. Results completed before cancellation remain available; incomplete positions stay empty.

## Why whole-game analysis takes longer than one engine panel

An engine panel usually searches one position: the position currently visible on the board. RustChess's **Analyze game** command searches every position so later navigation is instant. A game with 66 plies has 67 positions including the initial board, so it requests 67 depth-limited searches.

RustChess also asks for two lines per position. `MultiPV 2` costs more search work than the single line used by MultiPV 1. As a result, comparing only the depth or time limit does not guarantee the same total workload: the number of positions and MultiPV setting must also match.

The parallel worker pool is intended to reduce elapsed time for a whole game. Each process uses one Stockfish thread and a 32 MB hash. The pool is capped at eight processes to avoid launching an unbounded number of engines. Actual speedup depends on CPU limits, other programs using the machine, position complexity, and the Stockfish build.

## Same-game timing comparison

Measured on 2026-12-27 using the supplied 66-ply PGN (67 positions) and the local Stockfish 18 AVX2 executable. Both approaches used `go movetime 500` and MultiPV 2. The pool used up to eight Stockfish processes with one thread and 32 MB hash each. The comparison used one Stockfish process with 12 threads and 256 MB hash, visiting positions from the final ply back to the initial position. Two sequential passes were measured; depth details were captured on the second pass.

| Approach | Total time | Ordinary depth reached (min / average / max) |
| --- | ---: | ---: |
| Up to eight single-threaded workers | 5.819 s | 11 / 15.67 / 45 |
| One 12-thread engine, last position to first | 33.973 s | 10 / 14.92 / 73 |

The first pass took 7.955 s for the pool and 33.986 s for the single engine. On the second pass, one position in each run reported `depth 245` with a mate score (`-M3`). This is a Stockfish mate-search marker, not a comparable ordinary depth, so the depth summary above excludes that one position; 66 positions are included in each summary. Across the two passes, the pool took about 6.9 s on average and the single engine about 34.0 s. The pool remains the production strategy; no strategy replacement was made.

## Useful comparison details

To identify why another program feels faster, these details would help:

- Was it analyzing one currently selected position or the entire game?
- Did it show one candidate or two (MultiPV 1 vs 2)?
- What depth did it actually reach, and was it a fixed depth or a time limit?
- How many threads and how much hash memory did it assign to Stockfish?
- Was its analysis result already cached from a previous visit?
- How many plies are in the game, and approximately how long did each program take?

If the other program is also analyzing every position, at the same depth or time limit and MultiPV 2, that would be a like-for-like comparison. If it is analyzing only the visible position, the current RustChess whole-game pass is doing substantially more work by design.

## Current implementation limits

- The analysis can use a time limit or depth limit; the initial time-limit default is 500 ms per position.
- The whole-game command always asks for up to two lines.
- Workers use a fixed 32 MB hash and one thread each; there are no user-facing thread/hash controls.
- RustChess submits the starting FEN and moves so Stockfish can detect repetitions.
- Editing a move, choosing another engine, or changing the search limit clears affected analysis results.

Relevant implementation: [`engine.rs`](../src/engine.rs) owns UCI workers and parsing; [`app.rs`](../src/app.rs) starts analysis, displays progress, and stores results by ply.
