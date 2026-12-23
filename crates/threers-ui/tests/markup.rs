//! UI written as Svelte-style markup, read at run time and kept in step
//! with Rust state.

use threers_ui::input::Input;
use threers_ui::markup::{Markup, Model, Value};
use threers_ui::{FixedWidthText, NodeId, Role, Ui};

#[derive(Clone, Default, PartialEq, Debug)]
struct Todo {
    id: u32,
    title: String,
    done: bool,
}
threers_ui::model_record!(Todo { id, title, done });

#[derive(Default)]
struct App {
    todos: Vec<Todo>,
    draft: String,
    filter: String,
    volume: f64,
    keys: Vec<String>,
    next: u32,
}

impl Model for App {
    threers_ui::model_fields!(todos, draft, filter, volume, keys);
    fn call(&mut self, action: &str, args: &[Value]) {
        match action {
            "add" if !self.draft.trim().is_empty() => {
                self.next += 1;
                self.todos.push(Todo {
                    id: self.next,
                    title: std::mem::take(&mut self.draft),
                    done: false,
                });
            }
            "remove" => {
                let id = args.first().map_or(0.0, Value::num) as u32;
                self.todos.retain(|t| t.id != id);
            }
            "reverse" => self.todos.reverse(),
            _ => {}
        }
    }
}

const TODOS: &str = r#"
<main>
  <h1>Todos ({todos.filter ? 0 : todos.length})</h1>
  <form>
    <input bind:value={draft} placeholder="What needs doing?" on:submit={add}>
    <button on:click={add} disabled={!draft}>Add</button>
  </form>
  <ul>
    {#each todos as todo, i (todo.id)}
      <li class:done={todo.done} id="todo-{todo.id}">
        <input type="checkbox" bind:checked={todos[i].done} aria-label="Done">
        <span class="title">{todo.title}</span>
        <button aria-label="Remove {todo.title}" on:click={() => remove(todo.id)}>×</button>
      </li>
    {:else}
      <li class="empty">Nothing to do</li>
    {/each}
  </ul>
  <p>{todos.length} {todos.length === 1 ? 'item' : 'items'}, <strong>{todos.length - todos.filter}</strong> left</p>
</main>
<style>
  .done .title { opacity: 0.5 }
  li.empty { font-style: italic }
</style>
"#;

struct Rig {
    ui: Ui,
    input: Input<App>,
    s: App,
    root: NodeId,
}

impl Rig {
    fn new(src: &str, s: App) -> Rig {
        let m = Markup::parse(src).unwrap();
        assert!(m.warnings.is_empty(), "{:?}", m.warnings);
        Rig::with(m, s)
    }

    fn with(m: Markup<App>, s: App) -> Rig {
        let mut ui = Ui::new();
        let mut input: Input<App> = Input::new();
        let root = ui.root();
        let v = m.mount(&mut ui, &mut input, &s, root);
        let mut r = Rig {
            ui,
            input,
            s,
            root: v.root(),
        };
        r.frame();
        r
    }

    fn frame(&mut self) {
        for _ in 0..2 {
            let t = self.input.now() + 0.016;
            self.input.tick(&mut self.ui, &mut self.s, t);
            self.ui.layout(600.0, 800.0, &mut FixedWidthText(7.0));
        }
    }

    fn q(&self, sel: &str) -> NodeId {
        self.ui
            .query_selector(self.root, sel)
            .unwrap_or_else(|| panic!("no `{sel}`"))
    }

    fn all(&self, sel: &str) -> Vec<NodeId> {
        self.ui.query_selector_all(self.root, sel)
    }

    fn click(&mut self, n: NodeId) {
        let r = self.ui.rect(n);
        self.input.click(
            &mut self.ui,
            &mut self.s,
            r.x + r.width / 2.0,
            r.y + r.height / 2.0,
        );
        self.frame();
    }

    fn keys(&mut self, k: &str) {
        self.input
            .simulate_keystrokes(&mut self.ui, &mut self.s, k)
            .unwrap();
        self.frame();
    }

    fn text(&self, n: NodeId) -> String {
        self.ui.text_content(n)
    }

    fn named(&self, role: Role, name: &str) -> NodeId {
        self.ui
            .accessibility_tree()
            .into_iter()
            .find(|a| a.role == role && a.name == name)
            .unwrap_or_else(|| panic!("no {role:?} {name:?}"))
            .id
    }
}

#[test]
fn a_todo_list_adds_checks_removes_and_reorders() {
    let mut r = Rig::new(TODOS, App::default());
    assert_eq!(r.text(r.q("li.empty")), "Nothing to do");
    assert!(r.ui.style(r.q("li.empty")).italic, "the template's style");
    // Typed into the bound field; Enter adds (on:submit), the field empties.
    let field = r.named(Role::TextBox, "What needs doing?");
    r.input.set_focus(&mut r.ui, &mut r.s, Some(field));
    r.keys("m i l k enter");
    assert_eq!(r.s.todos.len(), 1);
    assert_eq!(r.s.draft, "");
    r.input.set_focus(&mut r.ui, &mut r.s, Some(field));
    r.keys("e g g s");
    assert_eq!(r.s.draft, "eggs");
    let add = r.named(Role::Button, "Add");
    r.click(add);
    r.input.set_focus(&mut r.ui, &mut r.s, Some(field));
    r.keys("t e a enter");
    assert_eq!(
        r.s.todos
            .iter()
            .map(|t| t.title.as_str())
            .collect::<Vec<_>>(),
        ["milk", "eggs", "tea"]
    );
    assert_eq!(r.all("li").len(), 3);
    assert_eq!(r.text(r.q("#todo-2 .title")), "eggs");
    assert_eq!(r.text(r.q("p")), "3 items, 3 left");
    // A checkbox bound inside a row; the row's class follows.
    let eggs_box = r.ui.query_selector(r.q("#todo-2"), "input").unwrap();
    r.click(eggs_box);
    assert!(r.s.todos[1].done);
    assert!(r.ui.has_class(r.q("#todo-2"), "done"));
    assert_eq!(r.ui.style(r.q("#todo-2 .title")).opacity, 0.5);
    // Rows keyed by id keep their nodes as the list turns round, and their
    // bindings follow: the box of "eggs" still checks "eggs".
    let eggs_row = r.q("#todo-2");
    r.s.call("reverse", &[]);
    r.frame();
    assert_eq!(r.q("#todo-2"), eggs_row, "the same node");
    assert_eq!(r.all("li")[0], r.q("#todo-3"));
    let eggs_box = r.ui.query_selector(eggs_row, "input").unwrap();
    r.click(eggs_box);
    assert!(!r.s.todos.iter().find(|t| t.id == 2).unwrap().done);
    // Removed by a handler with an argument from its row.
    let remove = r.named(Role::Button, "Remove milk");
    r.click(remove);
    assert_eq!(r.s.todos.len(), 2);
    assert!(r.ui.query_selector(r.root, "#todo-1").is_none());
    // Landmarks and roles, as HTML has them.
    let tree = r.ui.accessibility_tree();
    assert!(tree.iter().any(|a| a.role == Role::Main));
    assert!(tree
        .iter()
        .any(|a| a.role == Role::Heading(1) && a.name.starts_with("Todos")));
    assert!(tree.iter().any(|a| a.role == Role::List));
    assert_eq!(tree.iter().filter(|a| a.role == Role::ListItem).count(), 2);
}

#[test]
fn a_disabled_button_does_not_act() {
    let mut r = Rig::new(TODOS, App::default());
    let add = r.named(Role::Button, "Add");
    r.click(add);
    assert!(r.s.todos.is_empty());
    let tree = r.ui.accessibility_tree();
    assert!(tree.iter().find(|a| a.id == add).unwrap().disabled);
}

#[test]
fn focus_stays_in_a_field_as_the_template_renders_again() {
    let mut r = Rig::new(
        r#"<div>{#if draft.length > 2}<p>Long enough</p>{/if}<input bind:value={draft} aria-label="Name"><span>{draft.toUpperCase()}</span></div>"#,
        App::default(),
    );
    let field = r.named(Role::TextBox, "Name");
    r.input.set_focus(&mut r.ui, &mut r.s, Some(field));
    r.keys("a b c d");
    assert_eq!(r.s.draft, "abcd");
    assert_eq!(
        r.input.focused(),
        Some(field),
        "the same field, still focused"
    );
    assert_eq!(r.text(r.q("span")), "ABCD");
    assert!(r.ui.query_selector(r.root, "p").is_some());
    // The state changed by the app: the field shows it.
    r.s.draft = "x".into();
    r.frame();
    assert_eq!(
        r.ui.accessibility_tree()
            .into_iter()
            .find(|a| a.id == field)
            .unwrap()
            .value
            .as_deref(),
        Some("x")
    );
}

#[test]
fn components_take_props_and_slots() {
    let m = Markup::<App>::parse(
        r#"
        <Card title="Shopping">
          <p>{todos.length} things</p>
        </Card>
        <Card title="Empty"/>
    "#,
    )
    .unwrap()
    .component(
        "Card",
        r#"
        <section class="card" aria-label={title}>
          <h2>{title}</h2>
          {#if $slot}<slot/>{:else}<p class="none">Nothing here</p>{/if}
        </section>
        <style>.card { padding: 12px }</style>
    "#,
    )
    .unwrap();
    let mut s = App::default();
    s.todos.push(Todo::default());
    let r = Rig::with(m, s);
    let cards = r.all("section.card");
    assert_eq!(cards.len(), 2);
    assert_eq!(
        r.ui.style(cards[0]).padding.left,
        12.0,
        "the component's style"
    );
    assert_eq!(r.text(cards[0]), "Shopping 1 things");
    assert_eq!(r.text(cards[1]), "Empty Nothing here");
    let tree = r.ui.accessibility_tree();
    assert!(tree
        .iter()
        .any(|a| a.role == Role::Region && a.name == "Shopping"));
}

#[test]
fn select_range_and_keys_are_bound() {
    let mut r = Rig::new(
        r#"
        <select bind:value={filter} aria-label="Show">
          {#each ['all', 'open', 'done'] as f}<option value={f}>{f.toUpperCase()}</option>{/each}
        </select>
        <input type="range" min="0" max="10" step="1" bind:value={volume} aria-label="Volume">
        <div tabindex="0" role="group" aria-label="Pad" on:keydown={keys = [...keys, event.key]}>pad</div>
    "#,
        App::default(),
    );
    let select = r.named(Role::ComboBox, "Show");
    r.input.set_focus(&mut r.ui, &mut r.s, Some(select));
    r.keys("enter down down enter");
    assert_eq!(r.s.filter, "open");
    let volume = r.named(Role::Slider, "Volume");
    r.input.set_focus(&mut r.ui, &mut r.s, Some(volume));
    r.keys("right right right");
    assert_eq!(r.s.volume, 3.0);
    // A spread list, as Svelte writes an append.
    let pad = r.named(Role::Group, "Pad");
    r.input.set_focus(&mut r.ui, &mut r.s, Some(pad));
    r.keys("x y");
    assert_eq!(r.s.keys, ["x", "y"]);
}

#[test]
fn keydown_handlers_see_the_key() {
    let mut r = Rig::new(
        r#"<div tabindex="0" aria-label="Pad" role="group" on:keydown={() => keys[keys.length] = event.key}>pad</div>"#,
        App::default(),
    );
    let pad = r.named(Role::Group, "Pad");
    r.input.set_focus(&mut r.ui, &mut r.s, Some(pad));
    r.keys("a b");
    assert_eq!(r.s.keys, ["a", "b"]);
}

#[test]
fn mistakes_in_a_template_say_where() {
    let e = Markup::<App>::parse("<div>\n  <p>{count +}</p>\n</div>")
        .err()
        .unwrap();
    assert_eq!(e.line, 2);
    assert!(e.message.contains("count +"), "{e}");
    let e = Markup::<App>::parse("<div><span></div>").err().unwrap();
    assert!(e.message.contains("closed by `</div>`"), "{e}");
    let e = Markup::<App>::parse("{#if x}<p>a</p>").err().unwrap();
    assert!(e.message.contains("{/if}"), "{e}");
    let m = Markup::<App>::parse(
        "<script>let x = 1</script><p>hi</p><style>p { frobnicate: 1 }</style>",
    )
    .unwrap();
    assert_eq!(m.warnings.len(), 2, "{:?}", m.warnings);
}

#[test]
fn a_plain_map_is_a_model_and_widgets_are_rust() {
    use std::collections::BTreeMap;
    let mut ui = Ui::new();
    let mut input: Input<BTreeMap<String, Value>> = Input::new();
    let mut s: BTreeMap<String, Value> = BTreeMap::new();
    s.insert("n".into(), Value::Num(2.0));
    let m = Markup::parse(r#"<Stars count={n}/><button on:click={n++}>more</button>"#)
        .unwrap()
        .widget("Stars", |props, _| {
            let n = props.get("count").map_or(0.0, Value::num) as usize;
            threers_ui::view::El::label("★".repeat(n))
        });
    let root = ui.root();
    let v = m.mount(&mut ui, &mut input, &s, root);
    ui.layout(400.0, 300.0, &mut FixedWidthText(7.0));
    assert_eq!(ui.text_content(v.root()), "★★ more");
    let b = ui.query_selector(v.root(), "button").unwrap();
    let r = ui.rect(b);
    input.click(&mut ui, &mut s, r.x + 2.0, r.y + 2.0);
    ui.layout(400.0, 300.0, &mut FixedWidthText(7.0));
    assert_eq!(ui.text_content(v.root()), "★★★ more");
}
