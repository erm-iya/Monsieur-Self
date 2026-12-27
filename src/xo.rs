pub const BOARD_SIZE: usize = 4;
const CELL_COUNT: usize = BOARD_SIZE * BOARD_SIZE;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cell {
    Empty,
    X,
    O,
}

impl Cell {
    fn to_char(self) -> char {
        match self {
            Self::Empty => '.',
            Self::X => 'X',
            Self::O => 'O',
        }
    }

    fn from_char(ch: char) -> Option<Self> {
        match ch {
            '.' | '0' => Some(Self::Empty),
            'X' => Some(Self::X),
            'O' => Some(Self::O),
            _ => None,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Empty => " ",
            Self::X => "❌",
            Self::O => "⭕",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GameStatus {
    InProgress,
    Win(Cell),
    Draw,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct XoBoard {
    cells: [Cell; CELL_COUNT],
    last_player_id: i64,
}

impl Default for XoBoard {
    fn default() -> Self {
        Self::new()
    }
}

impl XoBoard {
    pub fn new() -> Self {
        Self {
            cells: [Cell::Empty; CELL_COUNT],
            last_player_id: 0,
        }
    }

    pub fn get(&self, row: usize, col: usize) -> Cell {
        self.cells[row * BOARD_SIZE + col]
    }

    pub fn last_player_id(&self) -> i64 {
        self.last_player_id
    }

    pub fn next_mark(&self) -> Cell {
        let xs = self.cells.iter().filter(|c| **c == Cell::X).count();
        let os = self.cells.iter().filter(|c| **c == Cell::O).count();
        if xs <= os { Cell::X } else { Cell::O }
    }

    pub fn play(&mut self, row: usize, col: usize, player_id: i64) -> Result<Cell, &'static str> {
        if row >= BOARD_SIZE || col >= BOARD_SIZE {
            return Err("invalid board coordinates");
        }
        if self.status() != GameStatus::InProgress {
            return Err("this game has already ended");
        }
        if self.last_player_id != 0 && self.last_player_id == player_id {
            return Err("wait for the other player's turn");
        }
        let idx = row * BOARD_SIZE + col;
        if self.cells[idx] != Cell::Empty {
            return Err("that cell is already occupied");
        }

        let mark = self.next_mark();
        self.cells[idx] = mark;
        self.last_player_id = player_id;
        Ok(mark)
    }

    pub fn status(&self) -> GameStatus {
        // Check rows.
        for r in 0..BOARD_SIZE {
            let first = self.get(r, 0);
            if first != Cell::Empty && (1..BOARD_SIZE).all(|c| self.get(r, c) == first) {
                return GameStatus::Win(first);
            }
        }
        // Check columns.
        for c in 0..BOARD_SIZE {
            let first = self.get(0, c);
            if first != Cell::Empty && (1..BOARD_SIZE).all(|r| self.get(r, c) == first) {
                return GameStatus::Win(first);
            }
        }
        // Check both main diagonals.
        let tl = self.get(0, 0);
        if tl != Cell::Empty && (1..BOARD_SIZE).all(|i| self.get(i, i) == tl) {
            return GameStatus::Win(tl);
        }
        let tr = self.get(0, BOARD_SIZE - 1);
        if tr != Cell::Empty && (1..BOARD_SIZE).all(|i| self.get(i, BOARD_SIZE - 1 - i) == tr) {
            return GameStatus::Win(tr);
        }

        if self.cells.iter().all(|c| *c != Cell::Empty) {
            GameStatus::Draw
        } else {
            GameStatus::InProgress
        }
    }

    /// Encode board state compactly so Telegram's 64-byte callback_data limit is never exceeded.
    pub fn encode_state(&self) -> String {
        self.cells.iter().map(|c| c.to_char()).collect()
    }

    pub fn decode_move(data: &str) -> Option<(usize, usize, Self)> {
        let mut parts = data.split(':');
        if parts.next()? != "xo" {
            return None;
        }
        let row = parts.next()?.parse::<usize>().ok()?;
        let col = parts.next()?.parse::<usize>().ok()?;
        let last_player_id = parts.next()?.parse::<i64>().ok()?;
        let encoded = parts.next()?;
        if row >= BOARD_SIZE || col >= BOARD_SIZE || encoded.len() != CELL_COUNT {
            return None;
        }
        let mut cells = [Cell::Empty; CELL_COUNT];
        for (idx, ch) in encoded.chars().enumerate() {
            cells[idx] = Cell::from_char(ch)?;
        }
        Some((
            row,
            col,
            Self {
                cells,
                last_player_id,
            },
        ))
    }

    pub fn encode_move(&self, row: usize, col: usize) -> String {
        format!(
            "xo:{row}:{col}:{}:{}",
            self.last_player_id,
            self.encode_state()
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn callback_data_fits_telegram_64_byte_limit() {
        let mut board = XoBoard::new();
        board.play(0, 0, 9_999_999_999).unwrap();
        let data = board.encode_move(3, 3);
        assert!(data.len() <= 64, "callback_data too long: {}", data.len());
        let (r, c, decoded) = XoBoard::decode_move(&data).unwrap();
        assert_eq!((r, c), (3, 3));
        assert_eq!(decoded, board);
    }

    #[test]
    fn detects_row_and_diagonal_wins() {
        let mut b = XoBoard::new();
        for c in 0..4 {
            b.play(0, c, 1).unwrap();
            if c < 3 {
                b.play(1, c, 2).unwrap();
            }
        }
        assert_eq!(b.status(), GameStatus::Win(Cell::X));

        let mut d = XoBoard::new();
        for i in 0..4 {
            d.play(i, 3 - i, 1).unwrap();
            if i < 3 {
                d.play(0, i, 2).unwrap();
            }
        }
        assert_eq!(d.status(), GameStatus::Win(Cell::X));
    }

    #[test]
    fn enforces_turns_and_occupied_cells() {
        let mut b = XoBoard::new();
        assert_eq!(b.play(0, 0, 1), Ok(Cell::X));
        assert!(b.play(0, 1, 1).is_err());
        assert!(b.play(0, 0, 2).is_err());
        assert_eq!(b.play(0, 1, 2), Ok(Cell::O));
    }
}
