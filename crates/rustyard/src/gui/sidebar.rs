use super::*;
use iced::widget::{center, column};

/// What the theme switch picks: the other theme, and back to following the
/// system when that is what the system shows, as on the website.
fn switch_to(dark: bool, system_dark: Option<bool>) -> ThemeChoice {
    match system_dark {
        Some(system) if system != dark => ThemeChoice::System,
        _ if dark => ThemeChoice::Light,
        _ => ThemeChoice::Dark,
    }
}

/// The mark on a list that folds: down while it is open, right while closed.
fn chevron(open: bool) -> &'static [&'static str] {
    if open { pixels::CHEVRON_DOWN } else { pixels::CHEVRON }
}

impl Rustyard {
    /// Categories with how many apps each has, the largest first.
    pub(super) fn category_counts(&self) -> Vec<(String, usize)> {
        let mut counts: Vec<(String, usize)> = Vec::new();
        for app in &self.index.apps {
            let Some(c) = &app.manifest.category else { continue };
            match counts.iter_mut().find(|(name, _)| name == c) {
                Some((_, n)) => *n += 1,
                None => counts.push((c.clone(), 1)),
            }
        }
        counts.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        counts
    }

    /// Programs found here whose Rust version is not installed yet.
    pub(super) fn swaps_waiting(&self) -> usize {
        self.swap_rows()
            .iter()
            .filter(|(_, app, ..)| self.receipt(app.id()).is_none())
            .count()
    }

    fn search_field(&self) -> Element<'_, Message> {
        let field = text_input(&format!("Search {} apps", self.index.apps.len()), &self.query)
            .id(iced::widget::Id::new(SEARCH))
            .on_input(Message::Query)
            .padding(iced::Padding {
                top: 9.0,
                right: 34.0,
                bottom: 9.0,
                left: 34.0,
            })
            .size(14)
            .style(style::search);
        let key: Option<Element<'_, Message>> = self.query.is_empty().then(|| {
            container(text("/").size(11).font(style::MONO))
                .padding([1, 6])
                .style(style::key)
                .into()
        });
        let marks = row![
            container(pixels::glyph(pixels::SEARCH, 1.5)).style(|t: &Theme| container::Style {
                text_color: Some(style::faint(t)),
                ..container::Style::default()
            }),
            Space::new().width(FILL),
            key,
        ]
        .padding([0, 11])
        .height(38)
        .align_y(Alignment::Center);
        stack![field, marks].into()
    }

    /// The pages down the left, on the page's own ground with a hairline
    /// beside them: the logo and search, the marketplace, then Settings, the
    /// theme switch and Star.
    pub(super) fn sidebar(&self) -> Element<'_, Message> {
        let updates = self.updates().len() + usize::from(self.own_release().is_some());
        let on_page = |page: Page| self.page == page && self.detail.is_none() && self.query.is_empty();
        let link = |icon: &'static [&'static str],
                    label: &'static str,
                    active: bool,
                    press: Message,
                    extra: Option<Element<'static, Message>>| {
            let mut r = row![
                container(pixels::glyph(icon, 2.0)).style(move |t: &Theme| container::Style {
                    text_color: Some(if active { style::ORANGE } else { style::muted(t) }),
                    ..container::Style::default()
                }),
                text(label)
                    .size(14)
                    .font(if active { style::MEDIUM } else { style::UI })
                    .width(FILL)
            ]
            .spacing(11)
            .height(FILL)
            .align_y(Alignment::Center);
            if let Some(e) = extra {
                r = r.push(e);
            }
            button(r)
                .width(FILL)
                .height(36)
                .padding([0, 10])
                .style(style::side_link(active))
                .on_press(press)
        };
        let count =
            |n: usize| -> Option<Element<'static, Message>> { (n > 0).then(|| faint(n.to_string()).size(12.5).into()) };
        let pending = (updates > 0).then(|| {
            container(text(updates.to_string()).size(11).font(style::SEMIBOLD))
                .padding([1, 6])
                .style(style::count)
                .into()
        });
        let brand = row![logo(26.0), text("rustyard").size(19).font(style::SEMIBOLD)]
            .spacing(9)
            .align_y(Alignment::Center);

        let browsing = on_page(Page::Browse);
        let open = self.categories_open || browsing;
        // As wide as the chevron that points down, so the row keeps still.
        let chevron = container(pixels::glyph(chevron(open), 1.5)).center_x(13.5);
        let mut pages = column![
            link(
                pixels::DISCOVER,
                "Discover",
                on_page(Page::Discover),
                Message::Nav(Page::Discover),
                None
            ),
            link(
                pixels::GRID,
                "Categories",
                browsing && self.category.is_none(),
                Message::ToggleCategories,
                Some(chevron.into())
            ),
        ]
        .spacing(2);
        if open {
            let mut sub = column![].spacing(1);
            for (c, n) in self.category_counts() {
                let active = browsing && self.category.as_deref() == Some(c.as_str());
                sub = sub.push(
                    button(
                        row![
                            text(capitalize(&c))
                                .size(13.5)
                                .font(if active { style::MEDIUM } else { style::UI })
                                .width(FILL),
                            faint(n.to_string()).size(12),
                        ]
                        .height(FILL)
                        .align_y(Alignment::Center),
                    )
                    .width(FILL)
                    .height(30)
                    .padding(iced::Padding {
                        top: 0.0,
                        right: 10.0,
                        bottom: 0.0,
                        left: 39.0,
                    })
                    .style(style::side_link(active))
                    .on_press(Message::Category(Some(c))),
                );
            }
            pages = pages.push(sub);
        }
        pages = pages
            .push(link(
                pixels::FLAME,
                self.oxidize_label(),
                on_page(Page::Oxidize),
                Message::Nav(Page::Oxidize),
                count(self.swaps_waiting()),
            ))
            .push(link(
                pixels::BOX,
                "My apps",
                on_page(Page::Apps),
                Message::Nav(Page::Apps),
                pending.or_else(|| count(self.receipts.len())),
            ));

        let dark = self.dark().unwrap_or(false);
        let switch = tooltip(
            button(center(pixels::glyph(
                if dark { pixels::SUN } else { pixels::MOON },
                2.0,
            )))
            .width(32)
            .height(32)
            .padding(0)
            .style(style::side_link(false))
            .on_press(Message::SetTheme(switch_to(dark, self.system_dark))),
            container(text(if dark { "Light mode" } else { "Dark mode" }).size(12))
                .padding([7, 10])
                .style(style::hint),
            tooltip::Position::Top,
        )
        .gap(6);
        let star = button(starred("Star", 13.0, style::UI).height(FILL))
            .height(32)
            .padding([0, 9])
            .style(style::secondary)
            .on_press(Message::Url(REPO.to_string()));
        let discord_label = row![pixels::glyph(pixels::DISCORD, 1.0), text("Discord").size(13)]
            .spacing(5)
            .align_y(Alignment::Center);
        let discord = button(discord_label.height(FILL))
            .height(32)
            .padding([0, 9])
            .style(style::secondary)
            .on_press(Message::Url(DISCORD.to_string()));

        let items = column![
            container(brand).padding(iced::Padding {
                top: 2.0,
                right: 10.0,
                bottom: 18.0,
                left: 10.0,
            }),
            container(self.search_field()).padding(iced::Padding {
                top: 0.0,
                right: 0.0,
                bottom: 14.0,
                left: 0.0,
            }),
            scrolled(pages).height(FILL),
            link(
                pixels::COG,
                "Settings",
                on_page(Page::Settings) || on_page(Page::Port),
                Message::Nav(Page::Settings),
                None
            ),
            container(soft_line()).padding([12, 10]),
            row![switch, Space::new().width(FILL), row![discord, star].spacing(6)]
                .align_y(Alignment::Center)
                .padding([0, 4]),
            container(faint(format!("{} apps · {}", self.index.apps.len(), self.sync_status)).size(12)).padding(
                iced::Padding {
                    top: 10.0,
                    right: 10.0,
                    bottom: 0.0,
                    left: 10.0,
                }
            ),
        ]
        .padding(iced::Padding {
            top: 8.0,
            right: 12.0,
            bottom: 16.0,
            left: 12.0,
        })
        .height(FILL);
        container(column![chrome::strip(false), items])
            .width(SIDEBAR)
            .height(FILL)
            .into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_chevron_points_down_while_the_categories_are_open() {
        assert_eq!(chevron(true), pixels::CHEVRON_DOWN);
        assert_eq!(chevron(false), pixels::CHEVRON);
    }

    #[test]
    fn the_switch_picks_the_other_theme_and_follows_the_system_back() {
        assert_eq!(switch_to(true, Some(true)), ThemeChoice::Light);
        assert_eq!(switch_to(false, Some(true)), ThemeChoice::System);
        assert_eq!(switch_to(false, Some(false)), ThemeChoice::Dark);
        assert_eq!(switch_to(true, Some(false)), ThemeChoice::System);
        assert_eq!(switch_to(false, None), ThemeChoice::Dark);
    }
}
