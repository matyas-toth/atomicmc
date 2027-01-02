use crate::arg::Arg;
use crate::rt::handlers;
use crate::{Player, PlayerExt, Result, Text, spawn};
use atomic_plugin_api::{ArgValue, CommandSpec};
use std::future::Future;
use std::rc::Rc;

/// Commands of a plugin, or the subcommands of a command.
pub struct Commands<'a>(&'a mut Vec<CommandSpec>);

impl Commands<'_> {
    /// Begin a command. It exists once [`Command::run`] or [`Command::group`] is called.
    pub fn command(&mut self, name: &str) -> Command<'_, ()> {
        Command::begin(self.0, name)
    }
}

/// A command that is being described.
#[must_use = "a command only exists after `.run(...)` or `.group(...)`"]
pub struct Command<'a, A> {
    list: &'a mut Vec<CommandSpec>,
    spec: CommandSpec,
    args: A,
}

impl<'a, A: Args> Command<'a, A> {
    /// What it does, in a few words. `/help` shows it.
    pub fn about(mut self, description: &str) -> Self {
        self.spec.description = description.into();
        self
    }

    /// Another name for it.
    pub fn alias(mut self, name: &str) -> Self {
        self.spec.aliases.push(name.into());
        self
    }

    /// Who lacks this permission neither sees nor runs it, nor its subcommands. The server checks again whenever
    /// it is run.
    pub fn permission(mut self, name: &str) -> Self {
        self.spec.permission = Some(name.into());
        self
    }

    /// Keep what somebody types behind it out of the log, and from the other plugins that hear of commands. For
    /// passwords and the like. Since 1.8.
    pub fn secret(mut self) -> Self {
        self.spec.secret = true;
        self
    }

    /// Let the console run it and its subcommands, too. `cx.player` is then the console: it has all permissions, gets the
    /// answers, and [`is_console`](Player::is_console) tells it apart. Whatever needs somebody in the game, such as
    /// [`info`](PlayerExt::info), fails with a message that says so. Without this the console is told that the command
    /// only works in the game. Since 1.12.
    pub fn console(mut self) -> Self {
        self.spec.console = true;
        self
    }

    /// Add an argument, see [`arg`](crate::arg). The handler gets them as a tuple, in this order.
    pub fn arg<X: Arg>(mut self, arg: X) -> Command<'a, A::With<X>> {
        self.spec.args.push(arg.spec());
        Command { list: self.list, spec: self.spec, args: self.args.with(arg) }
    }

    /// What happens when somebody runs it. It gets the context and the arguments as a tuple: `()` for none,
    /// `(name,)` for one, `(name, amount)` for two. An error is shown to the player in red.
    pub fn run<O: Outcome>(self, handler: impl Fn(&CommandContext, A::Values) -> O + 'static) {
        self.finish(move |cx, values| handler(&cx, values).result());
    }

    /// Like [`run`](Self::run) for a handler that waits for something, such as a transfer.
    pub fn run_async<O, F>(self, handler: impl Fn(CommandContext, A::Values) -> F + 'static)
    where
        O: Outcome,
        F: Future<Output = O> + 'static,
    {
        self.finish(move |cx, values| {
            let work = handler(cx.clone(), values);
            spawn(async move {
                if let Err(e) = work.await.result() {
                    cx.error(e.message);
                }
            });
            Ok(())
        });
    }

    fn finish(mut self, run: impl Fn(CommandContext, A::Values) -> Result<()> + 'static) {
        let args = self.args;
        let handler = move |player: Player, values: Vec<Option<ArgValue>>| {
            let values = args.read(values, &player)?;
            run(CommandContext { player }, values)
        };
        self.spec.handler = Some(register(handler));
        self.list.push(self.spec);
    }
}

impl<'a> Command<'a, ()> {
    pub(crate) fn begin(list: &'a mut Vec<CommandSpec>, name: &str) -> Self {
        Self { list, spec: CommandSpec { name: name.into(), ..CommandSpec::default() }, args: () }
    }

    /// Give it subcommands.
    ///
    /// ```
    /// # use atomic_sdk::prelude::*;
    /// # fn setup(app: &mut App) -> Result<()> {
    /// app.command("home").group(|home| {
    ///     home.command("set").arg(arg::word("name")).run(|cx, (name,)| cx.reply(format!("{name} is here now")));
    ///     home.command("list").run(|cx, ()| cx.reply("You have no home yet"));
    /// });
    /// # Ok(())
    /// # }
    /// ```
    pub fn group(mut self, describe: impl FnOnce(&mut Commands)) {
        describe(&mut Commands(&mut self.spec.subcommands));
        self.list.push(self.spec);
    }

    /// What it does without a subcommand. Comes before [`group`](Self::group).
    pub fn alone<O: Outcome>(mut self, handler: impl Fn(&CommandContext) -> O + 'static) -> Self {
        self.spec.handler = Some(register(move |player, _| handler(&CommandContext { player }).result()));
        self
    }
}

fn register(handler: impl Fn(Player, Vec<Option<ArgValue>>) -> Result<()> + 'static) -> u32 {
    handlers(|h| {
        h.commands.push(Rc::new(handler));
        h.commands.len() as u32 - 1
    })
}

/// Who ran a command, and how to answer.
#[derive(Clone)]
pub struct CommandContext {
    /// The console, too, for commands with [`Command::console`].
    pub player: Player,
}

impl CommandContext {
    pub fn reply(&self, text: impl Into<Text>) {
        self.player.tell(text);
    }

    /// Answer in red.
    pub fn error(&self, text: impl Into<Text>) {
        self.player.tell(Text::new("").red().append(text));
    }
}

/// What a handler may return: nothing, or a [`Result`].
pub trait Outcome {
    #[doc(hidden)]
    fn result(self) -> Result<()>;
}

impl Outcome for () {
    fn result(self) -> Result<()> {
        Ok(())
    }
}

impl Outcome for Result<()> {
    fn result(self) -> Result<()> {
        self
    }
}

/// The arguments of a command.
pub trait Args: 'static {
    type Values: 'static;
    type With<X: Arg>: Args;

    #[doc(hidden)]
    fn with<X: Arg>(self, arg: X) -> Self::With<X>;
    #[doc(hidden)]
    fn read(&self, values: Vec<Option<ArgValue>>, sender: &Player) -> Result<Self::Values>;
}

macro_rules! args {
    ($($arg:ident)* => $($more:ident)+) => {
        #[allow(non_snake_case, unused)]
        impl<$($arg: Arg),*> Args for ($($arg,)*) {
            type Values = ($($arg::Value,)*);
            type With<X: Arg> = ($($arg,)* X,);

            fn with<X: Arg>(self, arg: X) -> Self::With<X> {
                let ($($arg,)*) = self;
                ($($arg,)* arg,)
            }

            fn read(&self, values: Vec<Option<ArgValue>>, sender: &Player) -> Result<Self::Values> {
                let ($($arg,)*) = self;
                let mut values = values.into_iter();
                Ok(($($arg.read(values.next().flatten(), sender)?,)*))
            }
        }
        args!(@next [$($arg)*] $($more)+);
    };
    (@next [$($arg:ident)*] $last:ident) => {
        #[allow(non_snake_case)]
        impl<$($arg: Arg,)* $last: Arg> Args for ($($arg,)* $last,) {
            type Values = ($($arg::Value,)* $last::Value,);
            type With<X: Arg> = Self;

            fn with<X: Arg>(self, _: X) -> Self {
                panic!("a command has eight arguments at most")
            }

            fn read(&self, values: Vec<Option<ArgValue>>, sender: &Player) -> Result<Self::Values> {
                let ($($arg,)* $last,) = self;
                let mut values = values.into_iter();
                Ok(($($arg.read(values.next().flatten(), sender)?,)* $last.read(values.next().flatten(), sender)?,))
            }
        }
    };
    (@next [$($arg:ident)*] $new:ident $($more:ident)+) => {
        args!($($arg)* $new => $($more)+);
    };
}

args!(=> A B C D E F G H);
