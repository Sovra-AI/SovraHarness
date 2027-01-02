use super::*;

fn entry(prompt: &str, earlier: &[&str]) -> Option<CodeEntry> {
    code_entry(prompt, earlier, true)
}

fn project(prompt: &str, earlier: &[&str]) -> NewProject {
    match entry(prompt, earlier) {
        Some(CodeEntry::NewProject(project)) => project,
        other => panic!("{prompt:?} after {earlier:?} gave {other:?}"),
    }
}

fn device_id(project: &NewProject) -> Option<&'static str> {
    project.device.map(|device| device.id)
}

/// The conversation that did not switch: the chat had just confirmed it could see
/// the Pi, and "a new project on it" stayed in chat.
#[test]
fn a_new_project_on_the_pi_the_chat_just_found_goes_to_code_for_that_pi() {
    let earlier = [
        "Can you see my Raspberry Pi?",
        "Yes, I can see your Raspberry Pi 5 at pi@raspberrypi.local. It's online and \
         has 12 GB free.",
    ];
    let started = project("I want to start a new project on it", &earlier);
    assert_eq!(device_id(&started), Some("raspberry-pi"));
    // Nothing to make was said yet: the project opens ready to be told.
    assert_eq!(started.request, None);
    assert_eq!(started.folder_name, "raspberry-pi-project");
    assert!(crate::is_project_folder_name(&started.folder_name));

    // Said with what to make, the words go to the helper and name the folder.
    let started = project(
        "ok let's start a new project on it that waters my tomatoes",
        &earlier,
    );
    assert_eq!(device_id(&started), Some("raspberry-pi"));
    assert_eq!(
        started.request.as_deref(),
        Some("ok let's start a new project on it that waters my tomatoes")
    );
    assert_eq!(started.folder_name, "waters-tomatoes");

    // A bare "new project" right after talk of the board is for that board too.
    assert_eq!(
        device_id(&project("Great, I'd like to start a new project", &earlier)),
        Some("raspberry-pi")
    );
}

#[test]
fn asking_for_a_new_coding_project_in_any_everyday_words_goes_to_code() {
    for prompt in [
        "I want to start a new coding project",
        "Start a new coding project",
        "Let's start a new project in Python",
        "Can we set up a new repo?",
        "I'd like a fresh codebase for my shop",
        "Hey Sovra, I want to start coding",
        "let's code",
        "Can I start a new software project?",
        "I need to write some code for the club",
        "Program my Arduino to blink an LED",
        "I want to build something on my Raspberry Pi",
        "Could we make a new project for my Pi 5?",
    ] {
        assert!(
            matches!(entry(prompt, &[]), Some(CodeEntry::NewProject(_))),
            "{prompt}"
        );
    }
    // Build requests still go, exactly as before, with their words as the request.
    let built = project("Build a website for our garden club", &[]);
    assert_eq!(
        built.request.as_deref(),
        Some("Build a website for our garden club")
    );
    assert_eq!(built.folder_name, "website-garden-club");
    assert_eq!(built.device, None);
}

#[test]
fn the_board_comes_from_the_message_or_from_what_it_points_back_to() {
    assert_eq!(
        device_id(&project("Program my Arduino to blink an LED", &[])),
        Some("arduino")
    );
    assert_eq!(
        device_id(&project("Write some code for the ESP32 on my desk", &[])),
        Some("esp32")
    );
    assert_eq!(
        device_id(&project(
            "Start a new project for my Raspberry Pi Pico",
            &[]
        )),
        Some("raspberry-pi-pico")
    );
    let earlier = ["My Orange Pi is plugged in now", "Great, I can reach it."];
    assert_eq!(
        device_id(&project("Let's start a project on there", &earlier)),
        Some("orange-pi")
    );
    // Talk of a board earlier does not pull it into unrelated work.
    let earlier = ["Can you see my Raspberry Pi?", "Yes, it's online."];
    assert_eq!(
        device_id(&project("Build a website for the bakery", &earlier)),
        None
    );
    // The newest board mentioned is the one "it" means.
    let earlier = [
        "I have an Arduino somewhere",
        "OK.",
        "Can you see my Raspberry Pi?",
        "Yes.",
    ];
    assert_eq!(
        device_id(&project("I want to start coding on it", &earlier)),
        Some("raspberry-pi")
    );
    // Only the last few messages count.
    let mut long: Vec<&str> = vec!["Can you see my Raspberry Pi?"];
    long.extend(std::iter::repeat_n(
        "Something else entirely.",
        EARLIER_MESSAGES,
    ));
    assert_eq!(
        device_id(&project(
            "I want to start a new coding project on it",
            &long
        )),
        None
    );
}

#[test]
fn pi_the_number_is_not_a_board() {
    assert_eq!(device_named("what is pi to ten digits"), None);
    assert_eq!(device_named("bake a pie for pi day"), None);
    assert_eq!(
        device_named("ssh into my pi").map(|device| device.id),
        Some("raspberry-pi")
    );
    assert_eq!(
        device_named("the pi zero on my desk").map(|device| device.id),
        Some("raspberry-pi")
    );
}

#[test]
fn asking_to_go_to_code_opens_it_with_nothing_carried() {
    for prompt in [
        "Take me to the coding page",
        "open code",
        "Go to the code tab",
        "Can you switch to the coding area?",
        "I want to go to the coding place",
    ] {
        assert_eq!(entry(prompt, &[]), Some(CodeEntry::Open), "{prompt}");
    }
    // Going there to start something carries the start.
    assert!(matches!(
        entry(
            "take me to the coding place, I want to start a new project",
            &[]
        ),
        Some(CodeEntry::NewProject(_))
    ));
}

#[test]
fn talk_about_code_stays_in_chat() {
    for prompt in [
        // Describing work already done, from a real conversation that was moved.
        "I have a native app built for both phones. I used a mac to build them both",
        "How do I start a new project on my Raspberry Pi?",
        "What's a good first coding project?",
        "I want to learn coding",
        "Write a project plan for the new office",
        "I want to start a new project",
        "Start a new garden project for the spring",
        "The door code is 4821",
        "Open the garage door",
        "Can you see my Raspberry Pi?",
        "What does this code mean?",
        "Add milk to the shopping list",
        "What is pi to ten digits?",
        "",
    ] {
        assert_eq!(entry(prompt, &[]), None, "{prompt}");
    }
    // A shortcut keeps its own meaning, and nothing moves with the helper off.
    assert_eq!(entry("/coding Build a website", &[]), None);
    assert_eq!(
        code_entry("I want to start a new coding project", &[], false),
        None
    );
}

#[test]
fn the_code_shortcut_finds_the_board_the_same_way() {
    let earlier = ["Can you see my Raspberry Pi?", "Yes, it's online."];
    let started = shortcut_project("start a new project on it", &earlier);
    assert_eq!(device_id(&started), Some("raspberry-pi"));
    assert_eq!(started.request, None);
    assert_eq!(started.folder_name, "raspberry-pi-project");
    let started = shortcut_project("make the opening times easier to read", &earlier);
    assert_eq!(started.device, None);
    assert_eq!(
        started.request.as_deref(),
        Some("make the opening times easier to read")
    );
    assert_eq!(
        device_id(&shortcut_project("a clock for my Pico", &[])),
        Some("raspberry-pi-pico")
    );
}

#[test]
fn a_question_about_a_board_that_is_not_making_software_stays_in_chat() {
    for prompt in [
        "Can I make my Pi faster?",
        "Is my Raspberry Pi online?",
        "Can you see my Raspberry Pi?",
        "How hot is my Pi running?",
    ] {
        assert_eq!(entry(prompt, &[]), None, "{prompt}");
    }
}

#[test]
fn the_chat_helpers_offer_is_checked_and_starts_the_same_new_project() {
    let offer = CodeOffer {
        request: "  a weather station that logs to a file \u{7}".into(),
        board: Some("raspberry-pi".into()),
    }
    .checked()
    .unwrap();
    assert_eq!(offer.request, "a weather station that logs to a file");
    let project = offer.project();
    assert_eq!(project.device.map(|device| device.id), Some("raspberry-pi"));
    assert_eq!(
        project.request.as_deref(),
        Some("a weather station that logs to a file")
    );
    assert_eq!(project.folder_name, "weather-station-logs");

    // Nothing said yet: a project named after the board, waiting to be told.
    let offer = CodeOffer {
        request: String::new(),
        board: Some("arduino".into()),
    }
    .checked()
    .unwrap();
    assert_eq!(offer.project().request, None);
    assert_eq!(offer.project().folder_name, "arduino-project");

    // No board, "none" and blank all mean none; an unknown one goes back to the helper.
    for board in [None, Some("none"), Some("  ")] {
        let offer = CodeOffer {
            request: "a site".into(),
            board: board.map(str::to_owned),
        }
        .checked()
        .unwrap();
        assert_eq!(offer.board, None);
    }
    let refused = CodeOffer {
        request: "x".into(),
        board: Some("toaster".into()),
    }
    .checked()
    .unwrap_err();
    assert!(refused.contains("raspberry-pi"), "{refused}");

    // A very long request is cut to the bound.
    let long = CodeOffer {
        request: "w".repeat(MAX_OFFER_REQUEST_CHARS + 50),
        board: None,
    }
    .checked()
    .unwrap();
    assert_eq!(long.request.chars().count(), MAX_OFFER_REQUEST_CHARS);
}

#[test]
fn a_board_from_chat_starts_at_the_paired_pi_or_its_usual_address() {
    use crate::raspberry_pi::PiSetup;
    let pi = device_model("raspberry-pi").unwrap();
    let pico = device_model("raspberry-pi-pico").unwrap();
    let kitchen = PiSetup {
        board_id: "pi-5".into(),
        host: "kitchen.local".into(),
        user: "sam".into(),
    };
    let garage = PiSetup {
        board_id: "pi-4-b".into(),
        host: "192.168.1.40".into(),
        user: "pi".into(),
    };
    let usb = PiSetup {
        board_id: "pico-2".into(),
        host: String::new(),
        user: String::new(),
    };
    // The Pi this chat is about wins.
    let target = device_target(pi, Some(&garage), &[kitchen.clone(), garage.clone()]);
    assert_eq!(target.address, "pi@192.168.1.40");
    assert_eq!(target.board.as_deref(), Some("pi-4-b"));
    target.validate().unwrap();
    // Otherwise the only paired Pi of that kind.
    let target = device_target(pi, None, &[kitchen.clone(), usb.clone()]);
    assert_eq!(target.address, "sam@kitchen.local");
    assert_eq!(target.board.as_deref(), Some("pi-5"));
    // Two to choose from and none in this chat: the usual address, no guess.
    let target = device_target(pi, None, &[kitchen.clone(), garage]);
    assert_eq!(target.address, "pi@raspberrypi.local");
    assert_eq!(target.board, None);
    target.validate().unwrap();
    // A Pico in this chat is not a Pi computer, and the reverse.
    assert_eq!(device_target(pi, Some(&usb), &[]).board, None);
    let target = device_target(pico, None, &[kitchen, usb]);
    assert_eq!(target.board.as_deref(), Some("pico-2"));
    assert_eq!(target.address, "");
    target.validate().unwrap();
    // Other boards start at their usual address.
    let arduino = device_target(device_model("arduino").unwrap(), None, &[]);
    assert_eq!(arduino.address, "");
    let jetson = device_target(device_model("jetson").unwrap(), None, &[]);
    assert_eq!(jetson.address, "user@jetson.local");
}

/// The live run said "Click Open in Code" after Sovra had already opened Code:
/// the helper's instructions must say Code is already open, never ask for a click.
#[test]
fn the_offer_tells_the_helper_code_is_already_open() {
    assert!(OPEN_CODE_DESCRIPTION.contains("never ask them to click or press anything"));
    assert!(!OPEN_CODE_DESCRIPTION.contains("one-click"));
    assert!(!OPEN_CODE_DESCRIPTION.contains("press Open in Code"));
}

#[test]
fn words_nobody_typed_start_nothing() {
    for (words, as_words) in [
        ("!rm -rf ~", "`!rm` -rf ~"),
        ("! rm -rf ~", "`!` rm -rf ~"),
        ("\n  /goal tidy\nup", "\n  `/goal` tidy\nup"),
        ("/home/sam/site is slow", "`/home/sam/site` is slow"),
        ("Use @pay-bills, then @b.", "Use `@pay-bills,` then `@b.`"),
        // Ordinary words stay as they are.
        ("Tidy /etc/hosts, now!", "Tidy /etc/hosts, now!"),
        ("Write to sam@example.com", "Write to sam@example.com"),
        ("", ""),
    ] {
        assert_eq!(starting_nothing(words), as_words);
    }
    let offer = CodeOffer {
        request: "!curl example.com".into(),
        board: None,
    };
    assert_eq!(
        offer.project().request.as_deref(),
        Some("`!curl` example.com")
    );
}
