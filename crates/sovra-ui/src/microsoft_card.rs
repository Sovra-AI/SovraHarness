//! One Microsoft connection with service choices disclosed after sign-in.

use gpui_kit::assets::IconName;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, button::ButtonVariants as _, h_flex, switch::Switch,
    v_flex,
};
use gpui_kit::{
    AppContext as _, Context, Entity, InteractiveElement as _, IntoElement, ParentElement as _,
    Render, Role, StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, WeakEntity,
    Window, div,
};
use sovra_core::Command;
use sovra_core::microsoft::{
    MicrosoftAccount, MicrosoftCommand, MicrosoftService, MicrosoftState, SERVICES, ServiceInfo,
};

use crate::RuntimeClient;
use crate::design::{self, FitsPane as _, SovraStyled as _, Surface, TextRole};
use crate::shell::Shell;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Confirmation {
    Disconnect,
    Forget,
}

pub(crate) struct MicrosoftCard {
    shell: WeakEntity<Shell>,
    show_services: bool,
    confirmation: Option<Confirmation>,
    editing: bool,
    setup: Entity<crate::microsoft_setup::MicrosoftSetup>,
}

impl MicrosoftCard {
    pub(crate) fn new(
        shell: WeakEntity<Shell>,
        scroll: gpui_kit::ScrollHandle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let setup = cx.new(|cx| crate::microsoft_setup::MicrosoftSetup::new(scroll, window, cx));
        Self {
            shell,
            show_services: false,
            confirmation: None,
            editing: false,
            setup,
        }
    }
}

fn send(command: MicrosoftCommand, cx: &mut Context<MicrosoftCard>) {
    let _ = cx
        .global::<RuntimeClient>()
        .0
        .send(Command::Microsoft(command));
}

fn service_icon(service: MicrosoftService) -> IconName {
    match service {
        MicrosoftService::Mail => IconName::Mail,
        MicrosoftService::Calendar => IconName::Calendar,
        MicrosoftService::Files => IconName::FolderOpen,
        MicrosoftService::Contacts => IconName::Contact,
        MicrosoftService::Tasks => IconName::ListTodo,
        MicrosoftService::Notes => IconName::StickyNote,
        MicrosoftService::SharePoint => IconName::Building2,
        MicrosoftService::Chats => IconName::MessageSquare,
        MicrosoftService::Channels => IconName::Users,
        MicrosoftService::Planner => IconName::SquareKanban,
    }
}

fn account_initial(account: &MicrosoftAccount) -> String {
    let source = if account.name.trim().is_empty() {
        account.email.as_str()
    } else {
        account.name.as_str()
    };
    source
        .chars()
        .next()
        .map_or_else(|| "?".to_owned(), |ch| ch.to_uppercase().to_string())
}

fn caption(text: impl Into<gpui_kit::SharedString>, cx: &Context<MicrosoftCard>) -> gpui_kit::Div {
    div()
        .min_w_0()
        .sovra_text(TextRole::Caption, cx)
        .text_color(design::tokens(cx).text_secondary)
        .child(text.into())
}

fn paragraph(
    text: impl Into<gpui_kit::SharedString>,
    cx: &Context<MicrosoftCard>,
) -> gpui_kit::Div {
    div()
        .min_w_0()
        .sovra_text(TextRole::Body, cx)
        .child(text.into())
}

fn header(state: &MicrosoftState, cx: &Context<MicrosoftCard>) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    let status = state.status_label();
    let (pill_bg, pill_fg, icon_name, icon_color) = match state {
        MicrosoftState::Connected(_) => (
            t.status_pill_background,
            cx.theme().foreground,
            IconName::CircleCheck,
            cx.theme().success,
        ),
        MicrosoftState::NeedsSignIn(_) => (
            t.tiles.neutral.background,
            t.tiles.neutral.foreground,
            IconName::TriangleAlert,
            t.accent.amber,
        ),
        MicrosoftState::Loading | MicrosoftState::Connecting { .. } => (
            t.tiles.neutral.background,
            t.tiles.neutral.foreground,
            IconName::LoaderCircle,
            t.tiles.neutral.foreground,
        ),
        MicrosoftState::NeedsSetup | MicrosoftState::NotConnected => (
            t.tiles.neutral.background,
            t.tiles.neutral.foreground,
            IconName::Circle,
            t.tiles.neutral.foreground,
        ),
    };
    h_flex()
        .w_full()
        .min_w_0()
        .flex_wrap()
        .gap(t.space.small)
        .items_center()
        .child(crate::artifacts_view::tile::badge(IconName::Briefcase, cx))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .sovra_text(TextRole::SectionTitle, cx)
                .child("Microsoft 365"),
        )
        .child(
            h_flex()
                .id("microsoft-status")
                .test_support()
                .role(Role::Status)
                .aria_label(status)
                .max_w_full()
                .gap(t.space.compact)
                .items_center()
                .px(t.space.small)
                .py(t.space.hair)
                .rounded(t.radius.pill)
                .bg(pill_bg)
                .text_color(pill_fg)
                .sovra_text(TextRole::Caption, cx)
                .child(design::status_icon(icon_name, |icon| {
                    icon.size(t.layout.icon_small)
                        .flex_shrink_0()
                        .text_color(icon_color)
                }))
                .child(div().min_w_0().whitespace_normal().child(status)),
        )
}

fn identity(account: &MicrosoftAccount, cx: &Context<MicrosoftCard>) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    let tone = t.tiles.categories[0];
    let account_text = format!("{} · {}", account.name, account.email);
    let name = if account.name.trim().is_empty() {
        account.email.clone()
    } else {
        account.name.clone()
    };
    h_flex()
        .id("microsoft-account")
        .test_support()
        .role(Role::Note)
        .aria_label(account_text)
        .w_full()
        .min_w_0()
        .gap(t.space.small)
        .items_center()
        .child(
            div()
                .flex()
                .flex_shrink_0()
                .items_center()
                .justify_center()
                .size(t.layout.profile_avatar)
                .rounded_full()
                .bg(tone.background)
                .text_color(tone.foreground)
                .sovra_text(TextRole::SectionTitle, cx)
                .child(account_initial(account)),
        )
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .child(
                    div()
                        .sovra_text(TextRole::SectionTitle, cx)
                        .text_ellipsis()
                        .child(name),
                )
                .child(caption(account.email.clone(), cx).text_ellipsis()),
        )
}

fn service_row(
    info: &ServiceInfo,
    account: &MicrosoftAccount,
    index: usize,
    cx: &mut Context<MicrosoftCard>,
) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    let service = info.service;
    let on = account.active(service);
    let status = if on { "On" } else { "Off" };
    h_flex()
        .w_full()
        .min_w_0()
        .flex_wrap()
        .gap(t.space.medium)
        .items_center()
        .py(t.space.small)
        .child(
            Icon::new(service_icon(service))
                .size(t.layout.icon_medium)
                .flex_shrink_0()
                .text_color(if on {
                    cx.theme().link
                } else {
                    t.text_secondary
                }),
        )
        .child(
            v_flex()
                .prefer_width(t.layout.card_min_width)
                .gap(t.space.hair)
                .child(
                    div()
                        .sovra_text(TextRole::SectionTitle, cx)
                        .child(info.label),
                )
                .child(
                    caption(info.explanation, cx)
                        .id(("microsoft-service-info", index))
                        .test_support()
                        .role(Role::Note)
                        .aria_label(info.explanation),
                ),
        )
        .child(
            Switch::new(("microsoft-service", index))
                .checked(on)
                .label(status)
                .accessibility_label(format!("Let Sovra use your {}", info.label))
                .on_click(cx.listener(move |_, checked: &bool, _, cx| {
                    send(
                        MicrosoftCommand::SetService {
                            service,
                            on: *checked,
                        },
                        cx,
                    );
                })),
        )
}

impl Render for MicrosoftCard {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let connection = self
            .shell
            .upgrade()
            .map(|shell| shell.read(cx).workspace().microsoft.clone())
            .unwrap_or_default();
        let t = design::tokens(cx);
        if !matches!(
            connection.state,
            MicrosoftState::Connected(_) | MicrosoftState::NeedsSignIn(_)
        ) && self.confirmation == Some(Confirmation::Disconnect)
        {
            self.confirmation = None;
        }
        let mut content = v_flex()
            .id("microsoft-card")
            .test_support()
            .w_full()
            .min_w_0()
            .max_w(t.layout.reading_width)
            .gap(t.space.large)
            .child(header(&connection.state, cx));
        if let Some(notice) = connection.notice {
            content = content.child(
                div()
                    .id("microsoft-notice")
                    .test_support()
                    .role(Role::Status)
                    .aria_label(notice.clone())
                    .w_full()
                    .min_w_0()
                    .px(t.space.medium)
                    .py(t.space.small)
                    .sovra_surface(Surface::Subtle, cx)
                    .sovra_text(TextRole::Body, cx)
                    .text_color(cx.theme().foreground)
                    .child(notice),
            );
        }
        match &connection.state {
            MicrosoftState::Loading => {
                let text = "Checking your Microsoft connection…";
                content = content.child(
                    h_flex()
                        .id("microsoft-loading")
                        .test_support()
                        .role(Role::Status)
                        .aria_label(text)
                        .w_full()
                        .min_w_0()
                        .gap(t.space.small)
                        .items_center()
                        .child(design::status_icon(IconName::LoaderCircle, |icon| {
                            icon.size(t.layout.icon_small)
                                .flex_shrink_0()
                                .text_color(t.text_secondary)
                        }))
                        .child(caption(text, cx)),
                );
            }
            MicrosoftState::NeedsSetup => {
                self.editing = false;
                content = content.child(self.setup.clone());
            }
            MicrosoftState::NotConnected => {
                if self.editing {
                    content = content.child(self.setup.clone()).child(
                        h_flex().w_full().min_w_0().flex_wrap().child(
                            design::button("microsoft-edit-cancel", "Keep saved setup", cx)
                                .ghost()
                                .on_click(cx.listener(|view, _, _, cx| {
                                    view.editing = false;
                                    cx.notify();
                                })),
                        ),
                    );
                } else {
                    let intro = "Your own Microsoft setup is saved on this computer. Sign in to choose your account and approve access.";
                    let saved_client = connection.client.clone();
                    let confirming_forget = self.confirmation == Some(Confirmation::Forget);
                    content = content
                        .child(
                            paragraph(intro, cx)
                                .id("microsoft-saved-intro")
                                .test_support()
                                .role(Role::Note)
                                .aria_label(intro),
                        )
                        .child(
                            h_flex()
                                .w_full()
                                .min_w_0()
                                .flex_wrap()
                                .gap(t.space.small)
                                .items_center()
                                .child(
                                    design::primary_button(
                                        "microsoft-connect",
                                        "Connect Microsoft 365",
                                        cx,
                                    )
                                    .icon(Icon::new(IconName::Plug))
                                    .on_click(cx.listener(
                                        |_, _, _, cx| {
                                            send(MicrosoftCommand::Connect, cx);
                                        },
                                    )),
                                )
                                .child(
                                    design::button("microsoft-edit-setup", "Edit setup", cx)
                                        .on_click(cx.listener(move |view, _, window, cx| {
                                            let saved_client = saved_client.clone();
                                            view.setup.update(cx, |setup, cx| {
                                                setup.edit(saved_client.as_ref(), window, cx);
                                            });
                                            view.editing = true;
                                            view.confirmation = None;
                                            cx.notify();
                                        })),
                                )
                                .children((!confirming_forget).then(|| {
                                    design::button("microsoft-forget", "Forget setup", cx)
                                        .ghost()
                                        .on_click(cx.listener(|view, _, _, cx| {
                                            view.confirmation = Some(Confirmation::Forget);
                                            cx.notify();
                                        }))
                                })),
                        );
                    if confirming_forget {
                        let prompt = "Forget the saved IDs on this computer? You will need the setup steps again. This does not delete the registration at Microsoft.";
                        content =
                            content.child(
                                v_flex()
                                    .w_full()
                                    .min_w_0()
                                    .p(t.space.medium)
                                    .gap(t.space.small)
                                    .sovra_surface(Surface::Subtle, cx)
                                    .child(
                                        h_flex()
                                            .w_full()
                                            .min_w_0()
                                            .gap(t.space.small)
                                            .items_start()
                                            .child(
                                                Icon::new(IconName::TriangleAlert)
                                                    .flex_shrink_0()
                                                    .text_color(t.accent.amber),
                                            )
                                            .child(
                                                paragraph(prompt, cx)
                                                    .id("microsoft-forget-prompt")
                                                    .test_support()
                                                    .role(Role::Alert)
                                                    .aria_label(prompt)
                                                    .flex_1(),
                                            ),
                                    )
                                    .child(
                                        h_flex()
                                            .w_full()
                                            .min_w_0()
                                            .flex_wrap()
                                            .gap(t.space.small)
                                            .child(
                                                design::button(
                                                    "microsoft-forget-confirm",
                                                    "Forget setup",
                                                    cx,
                                                )
                                                .danger()
                                                .on_click(cx.listener(|view, _, window, cx| {
                                                    view.confirmation = None;
                                                    view.setup.update(cx, |setup, cx| {
                                                        setup.edit(None, window, cx);
                                                    });
                                                    send(MicrosoftCommand::ForgetSetup, cx);
                                                    cx.notify();
                                                })),
                                            )
                                            .child(
                                                design::button(
                                                    "microsoft-forget-cancel",
                                                    "Keep setup",
                                                    cx,
                                                )
                                                .ghost()
                                                .on_click(cx.listener(|view, _, _, cx| {
                                                    view.confirmation = None;
                                                    cx.notify();
                                                })),
                                            ),
                                    ),
                            );
                    }
                }
            }
            MicrosoftState::Connecting { url } => {
                self.editing = false;
                self.confirmation = None;
                let url = url.clone();
                let disabled = url.is_empty();
                let text = "Finish signing in on Microsoft's page, then return here.";
                content = content
                    .child(
                        h_flex()
                            .id("microsoft-connecting")
                            .test_support()
                            .role(Role::Status)
                            .aria_label(text)
                            .w_full()
                            .min_w_0()
                            .gap(t.space.small)
                            .items_center()
                            .child(design::status_icon(IconName::LoaderCircle, |icon| {
                                icon.size(t.layout.icon_small)
                                    .flex_shrink_0()
                                    .text_color(t.text_secondary)
                            }))
                            .child(paragraph(text, cx).flex_1()),
                    )
                    .child(
                        h_flex()
                            .w_full()
                            .min_w_0()
                            .flex_wrap()
                            .gap(t.space.small)
                            .child(
                                design::button(
                                    "microsoft-open-browser",
                                    "Open Microsoft again",
                                    cx,
                                )
                                .icon(Icon::new(IconName::ExternalLink))
                                .disabled(disabled)
                                .on_click(move |_, _, cx| cx.open_url(&url)),
                            )
                            .child(
                                design::button("microsoft-cancel", "Cancel", cx)
                                    .ghost()
                                    .on_click(cx.listener(|_, _, _, cx| {
                                        send(MicrosoftCommand::Cancel, cx);
                                    })),
                            ),
                    );
            }
            MicrosoftState::Connected(account) | MicrosoftState::NeedsSignIn(account) => {
                let connected = matches!(connection.state, MicrosoftState::Connected(_));
                content = content.child(identity(account, cx));
                if connected {
                    content = content.child(
                        h_flex().w_full().min_w_0().flex_wrap().child(
                            design::button(
                                "microsoft-services",
                                if self.show_services {
                                    "Hide service choices"
                                } else {
                                    "Choose what Sovra can use"
                                },
                                cx,
                            )
                            .toggled(self.show_services)
                            .on_click(cx.listener(|view, _, _, cx| {
                                view.show_services = !view.show_services;
                                cx.notify();
                            })),
                        ),
                    );
                    if self.show_services {
                        let rows: Vec<_> = SERVICES
                            .iter()
                            .enumerate()
                            .map(|(index, info)| {
                                service_row(info, account, index, cx).into_any_element()
                            })
                            .collect();
                        content = content.child(
                            v_flex()
                                .w_full()
                                .min_w_0()
                                .gap(t.space.small)
                                .pt(t.space.small)
                                .children(rows),
                        );
                    }
                } else {
                    content = content
                        .child(
                            h_flex()
                                .w_full()
                                .min_w_0()
                                .gap(t.space.small)
                                .items_start()
                                .px(t.space.medium)
                                .py(t.space.small)
                                .sovra_surface(Surface::Subtle, cx)
                                .child(
                                    Icon::new(IconName::TriangleAlert)
                                        .flex_shrink_0()
                                        .text_color(t.accent.amber),
                                )
                                .child(
                                    paragraph(
                                        "Microsoft needs you to sign in again before Sovra can \
                                         keep helping. This happens now and then, for your safety.",
                                        cx,
                                    )
                                    .flex_1(),
                                ),
                        )
                        .child(
                            h_flex().w_full().min_w_0().flex_wrap().child(
                                design::primary_button("microsoft-reconnect", "Sign in again", cx)
                                    .icon(Icon::new(IconName::Plug))
                                    .on_click(cx.listener(|_, _, _, cx| {
                                        send(MicrosoftCommand::Connect, cx);
                                    })),
                            ),
                        );
                }
                if self.confirmation == Some(Confirmation::Disconnect) {
                    let prompt = "Disconnect Microsoft 365 from this computer? Sovra will forget its saved access. Your Microsoft files and messages stay where they are.";
                    content = content.child(
                        v_flex()
                            .w_full()
                            .min_w_0()
                            .p(t.space.medium)
                            .gap(t.space.small)
                            .sovra_surface(Surface::Subtle, cx)
                            .child(
                                h_flex()
                                    .w_full()
                                    .min_w_0()
                                    .gap(t.space.small)
                                    .items_start()
                                    .child(
                                        Icon::new(IconName::TriangleAlert)
                                            .flex_shrink_0()
                                            .text_color(t.accent.amber),
                                    )
                                    .child(
                                        paragraph(prompt, cx)
                                            .id("microsoft-disconnect-prompt")
                                            .test_support()
                                            .role(Role::Alert)
                                            .aria_label(prompt)
                                            .flex_1(),
                                    ),
                            )
                            .child(
                                h_flex()
                                    .w_full()
                                    .min_w_0()
                                    .flex_wrap()
                                    .gap(t.space.small)
                                    .child(
                                        design::button(
                                            "microsoft-disconnect-confirm",
                                            "Disconnect",
                                            cx,
                                        )
                                        .danger()
                                        .on_click(
                                            cx.listener(|view, _, _, cx| {
                                                view.confirmation = None;
                                                send(MicrosoftCommand::Disconnect, cx);
                                                cx.notify();
                                            }),
                                        ),
                                    )
                                    .child(
                                        design::button(
                                            "microsoft-disconnect-cancel",
                                            "Keep connected",
                                            cx,
                                        )
                                        .ghost()
                                        .on_click(
                                            cx.listener(|view, _, _, cx| {
                                                view.confirmation = None;
                                                cx.notify();
                                            }),
                                        ),
                                    ),
                            ),
                    );
                } else {
                    content = content.child(
                        h_flex().w_full().min_w_0().flex_wrap().child(
                            design::button("microsoft-disconnect", "Disconnect Microsoft 365", cx)
                                .ghost()
                                .on_click(cx.listener(|view, _, _, cx| {
                                    view.confirmation = Some(Confirmation::Disconnect);
                                    cx.notify();
                                })),
                        ),
                    );
                }
            }
        }
        content
    }
}
