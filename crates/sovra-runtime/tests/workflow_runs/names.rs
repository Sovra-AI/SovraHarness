//! Two workflows of one name. The list gives the second a number, and everything else
//! that names it gives it the same one, or a person answers for the wrong one.

use super::*;

/// The title in the bell of the item for this run's question.
fn in_the_bell(screen: &mut Screen, says: &str) {
    screen.until("the bell to name it", |screen| {
        let mut items = screen.bell.iter();
        items.any(|item| item.title == says).then_some(())
    });
}

#[test]
fn the_second_workflow_of_a_name_is_called_what_the_list_calls_it() {
    let computer = Computer::that_keeps_workflows();
    let mut screen = computer.start();
    let first = screen.asking_workflow("Say Hello");
    pause(Duration::from_millis(5));
    let second = screen.asking_workflow("Say Hello");
    let DeskEvent::Listed { workflows, .. } = screen.desk(DeskCommand::List) else {
        panic!("the workflows are listed");
    };
    let listed = |id: &WorkflowId| {
        let row = workflows.iter().find(|row| row.id == *id);
        row.expect("it is listed").shown_as.clone()
    };
    assert_eq!(listed(&first.id), "Say Hello");
    assert_eq!(listed(&second.id), "Say Hello (2)");

    let one = screen.started(&first, "press-1");
    assert_eq!(screen.question(&one).title, "Say Hello");
    in_the_bell(&mut screen, "Your workflow \"Say Hello\" needs you");
    let two = screen.started(&second, "press-2");
    assert_eq!(screen.question(&two).title, "Say Hello (2)");
    in_the_bell(&mut screen, "Your workflow \"Say Hello (2)\" needs you");
    let watched = screen.until("the second run to be watched", |screen| {
        let watched = screen.runs.watched.clone();
        watched.filter(|watched| watched.run == two)
    });
    assert_eq!(watched.title, "Say Hello (2)");
    screen.close();

    // The same after a restart, before anybody has opened either.
    let mut screen = computer.start();
    screen.send(WorkflowCommand::ListQuestions);
    assert_eq!(screen.question(&two).title, "Say Hello (2)");
    assert_eq!(screen.question(&one).title, "Say Hello");

    // Once the first is called something else, there is one of that name.
    let renamed = vec![Edit::Rename {
        title: Some("Say Goodbye".to_owned()),
        description: None,
    }];
    screen.change(&first.id, renamed);
    screen.send(WorkflowCommand::ListQuestions);
    screen.until("both to have a name of their own", |screen| {
        let title = |run: &RunId| {
            let mut rows = screen.runs.questions.iter();
            rows.find(|row| row.run == *run)
                .map(|row| row.title.as_str())
        };
        (title(&one) == Some("Say Goodbye") && title(&two) == Some("Say Hello")).then_some(())
    });
    screen.close();
}

/// The number of one that is deleted goes to nobody, and the one after it moves up.
#[test]
fn a_workflow_that_is_deleted_gives_its_name_back() {
    let computer = Computer::new();
    let mut screen = computer.start();
    let first = screen.build("Say Hello", vec![say("say", "Hello")]);
    pause(Duration::from_millis(5));
    let second = screen.asking_workflow("Say Hello");
    screen.desk(DeskCommand::Delete {
        id: first.id.clone(),
        by: PersonAt::ThisComputer,
    });
    let run = screen.started(&second, "press-1");
    assert_eq!(screen.question(&run).title, "Say Hello");
    screen.close();
}
