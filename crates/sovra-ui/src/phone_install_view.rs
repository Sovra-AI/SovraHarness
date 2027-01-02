//! Phone installation starts in Connections or Skills, with a guided handoff in Chat.

use gpui_kit::assets::IconName;
use gpui_kit::component::{
    ActiveTheme as _, Icon, WindowExt as _, button::ButtonVariants as _, h_flex,
    notification::Notification, v_flex,
};
use gpui_kit::{
    AnyElement, ClipboardItem, Context, InteractiveElement as _, IntoElement as _,
    ParentElement as _, StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, div,
};
use sovra_core::{
    Command, NavTab,
    phone_install::{
        InstallChannel, PhoneInstallCommand, PhoneInstallEvent, PhoneInstallResult,
        PhoneLookupError, PhonePlatform,
    },
    remote_control::RemoteCommand,
};

use crate::{
    RuntimeClient,
    connections_view::scan_code_named,
    design::{self, SovraStyled as _, Surface, TextRole, library::make_tone},
    models_view::{ModelsView, caption},
    remote_control_view::is_remote_input,
    shell::Shell,
    skill_library::tile,
};

const UNTESTED: &str = "Untested on a phone";

pub(crate) struct InstallPhone(pub PhonePlatform);
impl gpui_kit::EventEmitter<InstallPhone> for ModelsView {}

#[derive(Default)]
pub(crate) struct PhoneInstallUi {
    request: u64,
    setup: Option<PhoneSetup>,
}

struct PhoneSetup {
    platform: PhonePlatform,
    result: Option<PhoneInstallResult>,
    copied: bool,
}

impl PhoneInstallUi {
    pub(crate) fn apply(&mut self, event: &PhoneInstallEvent) {
        if self.request == event.request
            && let Some(setup) = &mut self.setup
        {
            setup.result = Some(event.result.clone());
        }
    }
}

impl ModelsView {
    pub(crate) fn render_phone_install_connections(
        columns: usize,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = design::tokens(cx);
        let choices = [
            (
                "install-android",
                "Install on Android",
                PhonePlatform::Android,
                t.board.kinds.start,
            ),
            (
                "install-iphone",
                "Install on iPhone or iPad",
                PhonePlatform::IPhone,
                t.board.kinds.file,
            ),
        ];
        v_flex()
            .id("connections-phone-apps")
            .test_support()
            .role(gpui_kit::Role::Group)
            .aria_label("Sovra on your phone")
            .w_full()
            .min_w_0()
            .border_t_1()
            .border_color(t.material_border)
            .pt(t.space.large)
            .gap(t.space.small)
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .items_center()
                    .gap(t.space.small)
                    .child(tile(IconName::Smartphone, t.tiles.categories[5], cx))
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .gap(t.space.hair)
                            .child(
                                div()
                                    .id("connections-phone-apps-title")
                                    .test_support()
                                    .role(gpui_kit::Role::Heading)
                                    .aria_label("Sovra on your phone")
                                    .sovra_text(TextRole::SectionTitle, cx)
                                    .child("Sovra on your phone"),
                            )
                            .child(
                                div()
                                    .w_full()
                                    .min_w_0()
                                    .whitespace_normal()
                                    .sovra_text(TextRole::Detail, cx)
                                    .text_color(t.text_secondary)
                                    .child("Use Sovra on your phone to talk to this computer."),
                            ),
                    ),
            )
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .grid()
                    .grid_cols(u16::try_from(columns.clamp(1, 2)).unwrap_or(1))
                    .gap(t.space.medium)
                    .children(choices.map(|(id, label, platform, tone)| {
                        let (ground, sign) = make_tone(tone, cx);
                        let lit = design::library::lifted(t.matte, cx.theme().foreground);
                        let group = gpui_kit::SharedString::from(format!("{id}-group"));
                        design::library::plain_button(id, cx)
                            .group(group.clone())
                            .accessibility_label(format!("{label}. {UNTESTED}"))
                            .w_full()
                            .min_w_0()
                            .h_auto()
                            .p_0()
                            .child(
                                h_flex()
                                    .w_full()
                                    .min_w_0()
                                    .items_center()
                                    .gap(t.space.small)
                                    .p(t.space.medium)
                                    .sovra_surface(Surface::Matte, cx)
                                    .rounded(t.radius.card)
                                    .group_hover(group, move |card| card.bg(lit))
                                    .child(
                                        h_flex()
                                            .flex_shrink_0()
                                            .size(t.board.tile)
                                            .items_center()
                                            .justify_center()
                                            .rounded(t.board.tile_radius)
                                            .bg(ground)
                                            .child(
                                                Icon::new(phone_icon(platform))
                                                    .size(t.board.icon)
                                                    .text_color(sign),
                                            ),
                                    )
                                    .child(
                                        v_flex()
                                            .flex_1()
                                            .min_w_0()
                                            .items_start()
                                            .gap(t.space.hair)
                                            .child(
                                                div()
                                                    .w_full()
                                                    .min_w_0()
                                                    .whitespace_normal()
                                                    .text_left()
                                                    .sovra_text(TextRole::Item, cx)
                                                    .child(label),
                                            )
                                            .child(
                                                div()
                                                    .w_full()
                                                    .min_w_0()
                                                    .whitespace_normal()
                                                    .text_left()
                                                    .sovra_text(TextRole::Detail, cx)
                                                    .text_color(t.text_secondary)
                                                    .child(UNTESTED),
                                            ),
                                    )
                                    .child(
                                        Icon::new(IconName::ChevronRight)
                                            .size(t.layout.icon_small)
                                            .flex_shrink_0()
                                            .text_color(sign),
                                    ),
                            )
                            .on_click(cx.listener(move |_, _, window, cx| {
                                if is_remote_input(cx) {
                                    window.push_notification(
                                        Notification::info(
                                            "Open Connections directly on your computer to install Sovra on your phone.",
                                        ),
                                        cx,
                                    );
                                    return;
                                }
                                cx.emit(InstallPhone(platform));
                            }))
                    })),
            )
            .into_any_element()
    }
}

impl Shell {
    pub(crate) fn check_phone_release(&mut self, platform: PhonePlatform, cx: &mut Context<Self>) {
        if is_remote_input(cx) {
            self.skill_menu.notice =
                Some("Open this directly on your computer to install Sovra on your phone.".into());
            cx.defer(|cx| {
                if let Some(window) = crate::window_host::window(cx) {
                    let _ = window.update(cx, |_, window, cx| {
                        window.push_notification(
                            Notification::info(
                                "Open this directly on your computer to install Sovra on your phone.",
                            ),
                            cx,
                        );
                    });
                }
            });
            self.refresh(cx);
            return;
        }
        self.select_tab(NavTab::Chat, cx);
        self.phone_install.request = self.phone_install.request.wrapping_add(1);
        let request = self.phone_install.request;
        let sent = cx.global::<RuntimeClient>().0.send(Command::PhoneInstall(
            PhoneInstallCommand::Check { request, platform },
        ));
        self.phone_install.setup = Some(PhoneSetup {
            platform,
            result: sent
                .err()
                .map(|_| PhoneInstallResult::Failed(PhoneLookupError::Unavailable)),
            copied: false,
        });
        cx.notify();
    }

    fn dismiss_phone_install(&mut self, cx: &mut Context<Self>) {
        self.phone_install.setup = None;
        let _ = cx
            .global::<RuntimeClient>()
            .0
            .send(Command::PhoneInstall(PhoneInstallCommand::Cancel));
        cx.notify();
    }

    pub(crate) fn render_phone_install_chat(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let setup = self.phone_install.setup.as_ref()?;
        let platform = setup.platform;
        let t = design::tokens(cx);
        let title = match platform {
            PhonePlatform::Android => "Install Sovra on Android",
            PhonePlatform::IPhone => "Install Sovra on iPhone or iPad",
        };
        let (status_icon, status) = match &setup.result {
            None => (
                IconName::LoaderCircle,
                "Looking for the latest official phone release…",
            ),
            Some(PhoneInstallResult::Ready { download, qr }) => (
                IconName::Download,
                match (download.channel, qr.is_empty()) {
                    (InstallChannel::AndroidPackage, false) => {
                        "Scan with your Android camera, then open the download and tap Install."
                    }
                    (InstallChannel::AndroidPackage, true) => {
                        "Open the link on your Android phone, then open the download and tap Install."
                    }
                    (InstallChannel::GooglePlay, false) => {
                        "Scan with your Android camera, then tap Install in Google Play."
                    }
                    (InstallChannel::GooglePlay, true) => {
                        "Open the link on your Android phone, then tap Install in Google Play."
                    }
                    (InstallChannel::AppStore, false) => {
                        "Scan with your iPhone or iPad camera, then tap Get in the App Store."
                    }
                    (InstallChannel::AppStore, true) => {
                        "Open the link on your iPhone or iPad, then tap Get in the App Store."
                    }
                    (InstallChannel::TestFlight, false) => {
                        "Scan with your iPhone or iPad camera, then follow the TestFlight steps to install Sovra."
                    }
                    (InstallChannel::TestFlight, true) => {
                        "Open the link on your iPhone or iPad, then follow the TestFlight steps to install Sovra."
                    }
                },
            ),
            Some(PhoneInstallResult::Unpublished) => (
                IconName::CircleAlert,
                "There’s no installable release for this phone yet.",
            ),
            Some(PhoneInstallResult::Failed(error)) => (
                IconName::CircleAlert,
                match error {
                    PhoneLookupError::Unavailable => {
                        "Sovra couldn’t check GitHub. Check your internet connection and try again."
                    }
                    PhoneLookupError::Busy => "GitHub is busy. Try again in a few minutes.",
                    PhoneLookupError::InvalidRelease => {
                        "The latest release has an invalid install link. Try again later."
                    }
                },
            ),
        };
        let ready = matches!(setup.result, Some(PhoneInstallResult::Ready { .. }));
        let mut card = v_flex()
            .w_full()
            .min_w_0()
            .gap(t.space.medium)
            .p(t.space.medium)
            .sovra_surface(Surface::Matte, cx)
            .child(
                h_flex()
                    .id("phone-install-status")
                    .test_support()
                    .role(gpui_kit::Role::Status)
                    .aria_label(status)
                    .w_full()
                    .min_w_0()
                    .items_start()
                    .gap(t.space.small)
                    .child(design::status_icon(status_icon, |icon| {
                        icon.size(t.layout.icon_medium)
                    }))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .sovra_text(TextRole::Body, cx)
                            .child(status),
                    ),
            );
        if let Some(PhoneInstallResult::Ready { download, qr }) = &setup.result {
            let link = download.url.clone();
            if !qr.is_empty() {
                card = card.child(v_flex().w_full().items_center().child(scan_code_named(
                    "phone-install-qr",
                    "Phone app installation QR code",
                    qr.clone(),
                    cx,
                )));
            }
            card = card.child(
                h_flex()
                    .flex_wrap()
                    .gap(t.space.small)
                    .items_center()
                    .child(
                        design::button("phone-install-copy", "Copy install link", cx)
                            .icon(IconName::Copy)
                            .on_click(cx.listener(move |shell, _, window, cx| {
                                if is_remote_input(cx) {
                                    window.push_notification(
                                        Notification::info(
                                            "Copy the install link directly on your computer.",
                                        ),
                                        cx,
                                    );
                                    return;
                                }
                                cx.write_to_clipboard(ClipboardItem::new_string(link.clone()));
                                if let Some(setup) = &mut shell.phone_install.setup {
                                    setup.copied = true;
                                }
                                cx.notify();
                            })),
                    )
                    .children(
                        setup
                            .copied
                            .then(|| caption("Link copied. Open it on your phone.", cx)),
                    ),
            );
        }

        if matches!(&setup.result, Some(PhoneInstallResult::Ready { download, .. }) if download.channel == InstallChannel::AndroidPackage)
        {
            card = card.child(caption(
                "If Android asks you to allow installs from your browser, follow its prompt. You can turn that permission off after installing Sovra.",
                cx,
            ));
        }
        if setup.result.is_some() && !ready {
            card = card.child(
                h_flex()
                    .w_full()
                    .flex_wrap()
                    .gap(t.space.small)
                    .child(
                        design::primary_button("phone-install-retry", "Check again", cx).on_click(
                            cx.listener(move |shell, _, _, cx| {
                                shell.check_phone_release(platform, cx);
                            }),
                        ),
                    )
                    .child(
                        design::button("phone-install-source", "View releases on GitHub", cx)
                            .ghost()
                            .icon(IconName::ExternalLink)
                            .on_click(cx.listener(move |_, _, window, cx| {
                                if is_remote_input(cx) {
                                    window.push_notification(
                                        Notification::info(
                                            "Open releases directly on your computer.",
                                        ),
                                        cx,
                                    );
                                    return;
                                }
                                cx.open_url(&format!(
                                    "https://github.com/{}/releases",
                                    platform.repository()
                                ));
                            })),
                    ),
            );
        }
        let pair = design::button(
            "phone-install-pair",
            if ready {
                "Pair my phone after installing"
            } else {
                "Pair a phone with Sovra installed"
            },
            cx,
        )
        .icon(IconName::Link)
        .on_click(cx.listener(|shell, _, window, cx| {
            if is_remote_input(cx) {
                window.push_notification(
                    Notification::info("Pair a phone directly on your computer."),
                    cx,
                );
                return;
            }
            shell.dismiss_phone_install(cx);
            shell.open_remote_control(cx);
            let _ = cx
                .global::<RuntimeClient>()
                .0
                .send(Command::RemoteControl(RemoteCommand::Start));
        }));
        let pair = if ready { pair.primary() } else { pair };
        Some(
            v_flex()
                .id("phone-install-chat")
                .test_support()
                .aria_label(title)
                .w_full()
                .flex_1()
                .min_h_0()
                .min_w_0()
                .p(t.space.medium)
                .overflow_y_scroll()
                .child(
                    v_flex()
                        .w_full()
                        .min_w_0()
                        .max_w(t.layout.dialog_width)
                        .mx_auto()
                        .items_start()
                        .gap(t.space.medium)
                        .child(
                            design::button("phone-install-close", "Back to chat", cx)
                                .ghost()
                                .icon(IconName::ArrowLeft)
                                .on_click(
                                    cx.listener(|shell, _, _, cx| shell.dismiss_phone_install(cx)),
                                ),
                        )
                        .child(
                            h_flex()
                                .w_full()
                                .min_w_0()
                                .gap(t.space.small)
                                .items_center()
                                .child(tile(phone_icon(platform), t.tiles.categories[1], cx))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .sovra_text(TextRole::PageTitle, cx)
                                        .child(title),
                                ),
                        )
                        .child(
                            caption("Installing on a real phone is untested.", cx)
                                .id("phone-install-untested")
                                .test_support()
                                .aria_label("Installing on a real phone is untested."),
                        )
                        .child(card)
                        .children(setup.result.is_some().then(|| {
                            v_flex()
                                .w_full()
                                .items_start()
                                .gap(t.space.small)
                                .border_t_1()
                                .border_color(t.material_border)
                                .pt(t.space.medium)
                                .child(caption(
                                    if ready {
                                        "Once Sovra is installed, connect it to this computer."
                                    } else {
                                        "Already have Sovra on your phone?"
                                    },
                                    cx,
                                ))
                                .child(pair)
                        })),
                )
                .into_any_element(),
        )
    }
}

fn phone_icon(platform: PhonePlatform) -> IconName {
    match platform {
        PhonePlatform::Android => IconName::Smartphone,
        PhonePlatform::IPhone => IconName::TabletSmartphone,
    }
}
