use crate::engine::Analysis;
use chess::{Board, ChessMove};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PositionRef {
    Mainline(usize),
    Variation(usize),
}

#[derive(Clone, Debug)]
pub struct VariationNode {
    pub parent: PositionRef,
    pub mv: ChessMove,
    pub board: Board,
    pub analysis: Option<Analysis>,
    deleted: bool,
}

#[derive(Clone, Debug, Default)]
pub struct VariationTree {
    nodes: Vec<VariationNode>,
}

impl VariationTree {
    pub fn append(&mut self, parent: PositionRef, mv: ChessMove, board: Board) -> usize {
        let id = self.nodes.len();
        self.nodes.push(VariationNode {
            parent,
            mv,
            board,
            analysis: None,
            deleted: false,
        });
        id
    }

    pub fn node(&self, id: usize) -> Option<&VariationNode> {
        self.nodes.get(id).filter(|node| !node.deleted)
    }

    pub fn set_analysis(&mut self, id: usize, analysis: Analysis) {
        if let Some(node) = self.nodes.get_mut(id) {
            node.analysis = Some(analysis);
        }
    }

    pub fn clear_analysis(&mut self) {
        for node in &mut self.nodes {
            node.analysis = None;
        }
    }

    pub fn child_after(&self, parent: PositionRef) -> Option<usize> {
        self.nodes
            .iter()
            .position(|node| !node.deleted && node.parent == parent)
    }

    pub fn child_matching(&self, parent: PositionRef, mv: ChessMove) -> Option<usize> {
        self.nodes
            .iter()
            .position(|node| !node.deleted && node.parent == parent && node.mv == mv)
    }

    pub fn moves_from(&self, parent: PositionRef) -> Vec<(usize, ChessMove)> {
        self.nodes
            .iter()
            .enumerate()
            .filter_map(|(id, node)| {
                (!node.deleted && node.parent == parent).then_some((id, node.mv))
            })
            .collect()
    }

    pub fn delete_subtree(&mut self, root: usize) {
        if self.node(root).is_none() {
            return;
        }
        let parent_ref = PositionRef::Variation(root);
        let descendants = self
            .nodes
            .iter()
            .enumerate()
            .filter_map(|(id, child)| (!child.deleted && child.parent == parent_ref).then_some(id))
            .collect::<Vec<_>>();
        for child in descendants {
            self.delete_subtree(child);
        }
        if let Some(node) = self.nodes.get_mut(root) {
            node.deleted = true;
        }
    }

    pub fn path_from_mainline(&self, id: usize) -> Option<(usize, Vec<ChessMove>)> {
        let (root, ids) = self.path_ids_from_mainline(id)?;
        let moves = ids
            .into_iter()
            .map(|node_id| self.nodes[node_id].mv)
            .collect();
        Some((root, moves))
    }

    pub fn path_ids_from_mainline(&self, id: usize) -> Option<(usize, Vec<usize>)> {
        let mut path = Vec::new();
        let mut cursor = id;
        loop {
            let node = self.node(cursor)?;
            path.push(cursor);
            match node.parent {
                PositionRef::Mainline(ply) => {
                    path.reverse();
                    return Some((ply, path));
                }
                PositionRef::Variation(parent_id) => cursor = parent_id,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{PositionRef, VariationTree};
    use crate::game::Game;
    use chess::{Board, BoardStatus, MoveGen, Square};
    use std::str::FromStr;

    fn mv(board: Board, from: Square, to: Square) -> chess::ChessMove {
        MoveGen::new_legal(&board)
            .find(|mv| mv.get_source() == from && mv.get_dest() == to)
            .unwrap()
    }

    fn uci(mv: &chess::ChessMove) -> String {
        let mut value = format!("{}{}", mv.get_source(), mv.get_dest());
        if let Some(piece) = mv.get_promotion() {
            value.push(match piece {
                chess::Piece::Queen => 'q',
                chess::Piece::Rook => 'r',
                chess::Piece::Bishop => 'b',
                chess::Piece::Knight => 'n',
                _ => '?',
            });
        }
        value
    }

    #[test]
    fn separate_branches_keep_parent_positions_and_are_reversible() {
        let game = Game::parse_pgn("1. e4 e5 2. Nf3 Nc6").unwrap();
        let original_moves = game.moves.clone();
        let original_positions = game.positions.clone();
        let mut tree = VariationTree::default();
        let root = PositionRef::Mainline(2);
        let board = game.positions[2];
        let first = mv(board, Square::B1, Square::C3);
        let first_id = tree.append(root, first, board.make_move_new(first));
        let first_board = tree.node(first_id).unwrap().board;
        let second = mv(first_board, Square::D7, Square::D6);
        let second_id = tree.append(
            PositionRef::Variation(first_id),
            second,
            first_board.make_move_new(second),
        );
        let alternate = mv(board, Square::D2, Square::D4);
        tree.append(root, alternate, board.make_move_new(alternate));
        let end_board = *game.positions.last().unwrap();
        let end_move = mv(end_board, Square::D2, Square::D4);
        let end_id = tree.append(
            PositionRef::Mainline(game.moves.len()),
            end_move,
            end_board.make_move_new(end_move),
        );
        assert_eq!(tree.path_from_mainline(second_id).unwrap().0, 2);
        assert_eq!(
            tree.path_from_mainline(second_id).unwrap().1,
            vec![first, second]
        );
        assert_eq!(tree.child_after(root), Some(first_id));
        assert_eq!(tree.moves_from(root).len(), 2);
        assert_eq!(tree.path_from_mainline(end_id).unwrap().0, game.moves.len());
        assert_eq!(
            tree.child_after(PositionRef::Variation(first_id)),
            Some(second_id)
        );
        assert_eq!(game.moves, original_moves);
        assert_eq!(game.positions, original_positions);
    }

    #[test]
    fn matching_children_are_reused_and_subtree_deletion_removes_nested_lines() {
        let board = Board::default();
        let first_move = mv(board, Square::E2, Square::E4);
        let first = board.make_move_new(first_move);
        let mut tree = VariationTree::default();
        let root = tree.append(PositionRef::Mainline(0), first_move, first);
        let reply = mv(first, Square::E7, Square::E5);
        tree.append(
            PositionRef::Variation(root),
            reply,
            first.make_move_new(reply),
        );
        assert_eq!(
            tree.child_matching(PositionRef::Mainline(0), first_move),
            Some(root)
        );
        tree.delete_subtree(root);
        assert!(tree.moves_from(PositionRef::Mainline(0)).is_empty());
        assert!(tree.node(root).is_none());
    }

    #[test]
    fn branch_move_application_handles_castling_en_passant_and_promotion() {
        let cases = [
            ("r3k2r/8/8/8/8/8/8/R3K2R w KQkq - 0 1", "e1g1"),
            ("4k3/8/8/3pP3/8/8/8/4K3 w - d6 0 1", "e5d6"),
            ("4k3/P7/8/8/8/8/8/4K3 w - - 0 1", "a7a8q"),
        ];
        for (fen, uci) in cases {
            let board = Board::from_str(fen).unwrap();
            let move_ = MoveGen::new_legal(&board)
                .find(|mv| self::uci(mv) == uci)
                .unwrap_or_else(|| panic!("move {uci} should be legal"));
            let next = board.make_move_new(move_);
            assert_ne!(next, board);
        }
    }

    #[test]
    fn branch_can_reach_checkmate() {
        let board = Board::from_str("7k/8/5KQ1/8/8/8/8/8 w - - 0 1").unwrap();
        let move_ = MoveGen::new_legal(&board)
            .find(|mv| mv.get_source() == Square::G6 && mv.get_dest() == Square::G7)
            .unwrap();
        let next = board.make_move_new(move_);
        assert_eq!(next.status(), BoardStatus::Checkmate);
    }
}
