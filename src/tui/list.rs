//! What all lists have in common: how they look and the keys to move around in them.

use ratatui::crossterm::event::KeyCode;
use ratatui::layout::{Margin, Rect};
use ratatui::style::Style;
use ratatui::text::Line;
use ratatui::widgets::{Block, List, ListState, Scrollbar, ScrollbarOrientation, ScrollbarState};
use ratatui::Frame;

/// The row that a key leads to, which can be past the end. A `page` is the rows that fit.
pub fn target(code: KeyCode, row: usize, page: usize) -> Option<usize> {
    Some(match code {
        KeyCode::Up | KeyCode::Char('k') => row.saturating_sub(1),
        KeyCode::Down | KeyCode::Char('j') => row + 1,
        KeyCode::PageUp => row.saturating_sub(page),
        KeyCode::PageDown => row + page,
        KeyCode::Home => 0,
        KeyCode::End => usize::MAX,
        _ => return None,
    })
}

/// Returns the rows that fit. If that isn't all of them, there is a scrollbar on the border.
pub fn draw(
    frame: &mut Frame,
    area: Rect,
    title: &str,
    lines: Vec<Line>,
    state: &mut ListState,
) -> usize {
    let len = lines.len();
    let list = List::new(lines)
        .block(Block::bordered().title(title))
        .highlight_symbol("> ")
        .highlight_style(Style::new().bold());
    frame.render_stateful_widget(list, area, state);

    let page = usize::from(area.height.saturating_sub(2));
    if page > 0 && len > page {
        let bar = Scrollbar::new(ScrollbarOrientation::VerticalRight)
            .begin_symbol(None)
            .end_symbol(None)
            .track_symbol(Some("│"));
        // It counts the positions of the list, and not its rows.
        let mut position = ScrollbarState::new(len - page + 1)
            .viewport_content_length(page)
            .position(state.offset());
        frame.render_stateful_widget(bar, area.inner(Margin::new(0, 1)), &mut position);
    }
    page
}

#[cfg(test)]
mod tests {
    use ratatui::backend::TestBackend;
    use ratatui::Terminal;

    use super::*;

    /// The right border of a list with room for 5 rows.
    fn border(rows: usize, selected: usize) -> String {
        let mut terminal = Terminal::new(TestBackend::new(12, 7)).unwrap();
        let mut state = ListState::default().with_selected(Some(selected));
        let lines = (0..rows).map(|n| Line::raw(n.to_string())).collect();
        let mut page = 0;
        terminal
            .draw(|frame| page = draw(frame, frame.area(), "", lines, &mut state))
            .unwrap();
        assert_eq!(page, 5);
        let buffer = terminal.backend().buffer();
        (0..7).map(|y| buffer[(11, y)].symbol()).collect()
    }

    #[test]
    fn the_scrollbar_shows_where_you_are() {
        assert_eq!(border(5, 4), "┐│││││┘");
        assert_eq!(border(10, 0), "┐███││┘");
        assert_eq!(border(10, 9), "┐││███┘");
        assert_eq!(border(100, 0), "┐█││││┘");
        assert_eq!(border(100, 99), "┐││││█┘");
    }

    #[test]
    fn keys_stay_in_the_list() {
        assert_eq!(target(KeyCode::PageDown, 3, 5), Some(8));
        assert_eq!(target(KeyCode::PageUp, 8, 5), Some(3));
        assert_eq!(target(KeyCode::PageUp, 3, 5), Some(0));
        assert_eq!(target(KeyCode::Up, 0, 5), Some(0));
        assert_eq!(target(KeyCode::Enter, 3, 5), None);
    }
}
