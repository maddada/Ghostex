//! Which services of Settings > Cloud Boxes sit on top, and the fold that holds the others.
//!
//! CDXC:CloudBoxes 2026-12-26 DECISION:
//! User: "the enabled ones should be at the top and the disabled should be under heading i can collapsed but inside this same card basically". A service that was set up and has a problem now (its sign-in ended, Docker isn't running) stays on top with the problem in its row, so it never hides. Of its heading: "the chevron for "not connected" has to be aligned with the green dot on the left [...] Same for the beginning of the text "not connected" with the text above". Since 2026-12-28 the dot is in the line under the name and the icon is what stands on the left, so the chevron is under the icons.
//! CDXC:CloudBoxes 2026-12-28 DECISION:
//! User, of the open "Not connected" fold under two connected services: "Why is this expanded by default? Please make it collapsed by default." Each time Settings opens, it is folded when anything is connected and open when nothing is, so a new user sees what to connect. Opened or folded by hand, it stays so while Settings is open. Until now one press was kept for good, which is why it was open here (supersedes that part of 2026-12-26).
use super::super::super::fields::{FoldFrame, FoldRow, settings_fold_row};
use super::super::super::palette::SettingsPalette;
use super::CloudBoxesTab;
use super::last_answers::{ASLEEP_BOXES, AWAKE_BOXES};
use super::model::status_summary;
use crate::app::window::native_modal_kit::tr_text;
use ghostex_gx_protocol::cloud_box::CloudProviderConnectionState;
use gpui::{
    Animation, AnimationExt as _, AnyElement, Context, Hsla, IntoElement as _, ParentElement as _,
    SharedString, Styled as _, div,
};
use std::time::Duration;

/// How long a service that just moved to the top stays tinted, so the eye finds it there.
const MOVED_WASH: Duration = Duration::from_millis(1600);

pub(super) struct ServiceGroups {
    pub(super) on: Vec<&'static str>,
    pub(super) rest_open: bool,
}

impl CloudBoxesTab {
    /// Whether the service is set up, or `None` while its server hasn't said.
    fn service_on(&self, id: &str) -> Option<bool> {
        if id == "agentbox" {
            let summary = status_summary(Some(self.status.as_ref()?));
            return Some(summary.supported && summary.installed == Some(true));
        }
        let provider = self.cloud.provider(id)?;
        if id == "local" {
            if provider.available {
                return Some(true);
            }
            // It has no sign-in: a box made with it says it was in use.
            let boxes = self.cloud.boxes.as_ref()?;
            return Some(boxes.iter().any(|b| b.provider.as_str() == id));
        }
        Some(!matches!(
            provider.state,
            CloudProviderConnectionState::NotConnected | CloudProviderConnectionState::Connecting
        ))
    }

    /// Whether nothing is set up and there is no box: the page then says what boxes are for and
    /// lets the user pick a service. What the last visit saw stands in for AgentBox until it
    /// answers. After the first answer the page keeps its shape until the user changes a service.
    pub(super) fn first_visit(&self, cx: &Context<Self>) -> bool {
        let has_box = self
            .cloud
            .boxes
            .as_ref()
            .is_some_and(|rows| !rows.is_empty())
            || (self.cloud.run_boxes.as_ref()).is_some_and(|rows| !rows.is_empty());
        // Until they are known, what the last visit saw counts.
        let had_box = self.cloud.boxes.is_none()
            && self.rows_to_come(AWAKE_BOXES, 0, cx) + self.rows_to_come(ASLEEP_BOXES, 0, cx) > 0;
        if has_box || had_box {
            return false;
        }
        let kept = self.cloud.sorted && !self.cloud.regroup;
        if let Some(drawn) = self.cloud.first_visit.filter(|_| kept) {
            return drawn;
        }
        !(self.listed_services().iter())
            .any(|(id, _)| self.service_on(id).unwrap_or_else(|| self.was_on(id, cx)))
    }

    /// Whether the last visit found the service set up.
    pub(super) fn was_on(&self, id: &str, cx: &Context<Self>) -> bool {
        (self.store.read(cx).cloud_services_on())
            .is_some_and(|last| last.iter().any(|known| known == id))
    }

    /// The groups of `ids`. What the last visit saw stands in for a service that hasn't answered,
    /// so the page opens in the shape it will have. Only the first answer may still put a row in the
    /// other group, when a service was connected or disconnected since. After it a row never moves
    /// by itself: AgentBox, which answers late, goes there the next time the page opens.
    pub(super) fn service_groups(
        &mut self,
        ids: &[&'static str],
        cx: &mut Context<Self>,
    ) -> ServiceGroups {
        let (last, chosen) = {
            let store = self.store.read(cx);
            (
                store.cloud_services_on().map(<[String]>::to_vec),
                store.cloud_services_open(),
            )
        };
        let states: Vec<Option<bool>> = ids.iter().map(|id| self.service_on(id)).collect();
        let settled = states.iter().all(Option::is_some);
        let mut on: Vec<&'static str> = (ids.iter().zip(&states))
            .filter(|(id, state)| state.unwrap_or_else(|| self.was_on(id, cx)))
            .map(|(id, _)| *id)
            .collect();
        if settled && last.is_none_or(|last| last != on) {
            let (store, on) = (self.store.clone(), on.clone());
            cx.defer(move |cx| store.update(cx, |store, cx| store.set_cloud_services_on(&on, cx)));
        }
        match &self.cloud.shown_on {
            Some(before) if self.cloud.regroup => {
                let moved = on.iter().filter(|id| !before.contains(id)).copied();
                self.cloud.moved.extend(moved);
            }
            Some(before) if self.cloud.sorted => on = before.clone(),
            _ => self.cloud.rest_open = None,
        }
        self.cloud.sorted |= self.cloud.providers.is_some();
        self.cloud.moved.retain(|id| on.contains(id));
        self.cloud.shown_on = Some(on.clone());
        // Kept for the visit: connecting the first service must not fold the rows away under the
        // pointer.
        let rest_open = *self.cloud.rest_open.get_or_insert(on.is_empty());
        let rest_open = chosen.unwrap_or(rest_open);
        ServiceGroups { on, rest_open }
    }

    /// The heading of the services that aren't set up, a row of the same card.
    pub(super) fn rest_heading(
        &self,
        p: &SettingsPalette,
        count: usize,
        open: bool,
        searching: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        settings_fold_row(
            p,
            FoldRow {
                id: "cloud-services-fold".into(),
                label: format!("{} ({count})", tr_text("Not connected")).into(),
                open: open || searching,
                frame: FoldFrame::ListRow,
                trailing: None,
                held_open: searching.then_some("Open while the search matches settings in it."),
            },
            move |page: &mut Self, _window, cx| {
                let store = page.store.clone();
                store.update(cx, |store, cx| store.set_cloud_services_open(!open, cx));
            },
            cx,
        )
    }

    /// The row of a service on top, tinted for a moment when it just moved there.
    pub(super) fn moved_row(
        &self,
        p: &SettingsPalette,
        id: &'static str,
        row: AnyElement,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if !self.cloud.moved.contains(&id) || cx.reduce_motion() {
            return row;
        }
        let wash = Hsla::from(p.foreground);
        div()
            .w_full()
            .child(row)
            .with_animation(
                SharedString::from(format!("cloud-service-moved-{id}")),
                Animation::new(MOVED_WASH),
                move |row, at| row.bg(wash.opacity(0.10 * (1.0 - at))),
            )
            .into_any_element()
    }
}
