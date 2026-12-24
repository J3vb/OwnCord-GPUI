//! Sharing the game that runs.

keys! {
    /// The heading over the switch.
    Activity = "Activity";
    /// The setting.
    ShareGame = "Share the game you are playing";
    /// What it does.
    ShareGameDesc =
        "Show other members which game you are playing. While this is on, OwnCord checks the programs running on this computer for a known game and sends only the game's name. While it is off, nothing is checked or sent.";
    /// What was found.
    GameDetected = "Detected now: {game}";
    /// Nothing was found.
    GameNone = "No game detected";
    /// The server's switch is off.
    GameServerOff = "Game activity is turned off on this server.";
    /// The heading over the list.
    YourGames = "Your games";
    /// What the list is.
    YourGamesDesc =
        "The games seen on this computer and the ones you added. Rename a game to show a different name, or turn Show to others off to never show it. These choices stay on this computer.";
    /// The list has no game.
    YourGamesEmpty =
        "No games yet. A game shows up here once it has been detected, or add one yourself.";
    /// A renamed game's own name.
    GameDetectedAs = "Detected as {game}";
    /// A program the user picked.
    GameAddedByYou = "Added by you";
    /// The switch of a game.
    GameShow = "Show to others";
    /// The button that opens the name field.
    GameRename = "Rename {game}";
    /// The name field.
    GameNameFor = "Name shown for {game}";
    /// How the name field works.
    GameNameHint =
        "Press Enter to save, Esc to cancel. Leave it blank to use the detected name.";
    /// The button that takes an added program away.
    GameRemove = "Remove {game}";
    /// The button that opens the list of programs.
    GameAdd = "Add a game";
    /// The heading over the programs.
    GamePick = "Pick a running program";
    /// What the programs are.
    GamePickDesc =
        "These are the programs running on this computer now. The list stays on this computer.";
    /// The filter of the programs.
    GameFilter = "Filter programs";
    /// The programs are being read.
    GameLooking = "Looking at running programs…";
    /// There are none.
    GameNoPrograms =
        "No programs found. Start the game first, then open this list again. Finding programs is not available on every computer.";
    /// The filter hides them all.
    GameNoMatch = "No program matches the filter.";
    /// The name cannot be used.
    GameBadName = "Enter a name of 1 to 128 characters.";
    /// The list of added games is full.
    GameListFull = "You have added the most games this list can hold. Remove one first.";
    /// Behind a game on a profile card: under a minute.
    GameJustStarted = "just started";
    /// Behind a game on a profile card.
    GameForMinutes = "for {count} min";
    /// Behind a game on a profile card.
    GameForHours = "for {hours} h";
    /// Behind a game on a profile card.
    GameForHoursMinutes = "for {hours} h {minutes} min";
    /// Adds the picked program.
    GameAddNow = "Add game";
}
