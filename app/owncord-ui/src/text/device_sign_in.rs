//! Signing in with a QR code, both ways.

keys! {
    /// Under Sign in: shows a code for a phone.
    QrSignIn = "Sign in with a QR code";
    /// The heading over the code.
    QrSignInTitle = "Sign in with your phone";
    /// What to do with the code.
    QrSignInSteps =
        "Open OwnCord on your phone, go to Settings › Account and tap {button}.";
    /// The button on the phone, inside the two texts that name it.
    QrScanButton = "Scan QR code";
    /// Under the code: its server and when a new one comes.
    QrSignInRenews = "{server} · new code in {left}";
    /// In place of the code.
    QrSignInCovered =
        "The code names your server, so it is hidden while streamer mode is on.";
    /// While a code is on its way.
    QrSignInLoading = "Getting a code…";
    /// Back to the form.
    QrSignInUsePassword = "Use a password instead";
    /// The heading over the number.
    QrSignInNumber = "Enter this number on your phone";
    /// What the number is for.
    QrSignInNumberHint =
        "{username} is approving. Your phone asks for it before it signs this computer in.";
    /// The code cannot be drawn.
    QrSignInNoCode = "The QR code could not be drawn.";
    /// The server is too old.
    ErrorNoPhoneSignIn = "This server does not support signing in with a QR code yet.";
    /// The phone said no, or the number was wrong.
    ErrorNotApproved = "The sign-in was not approved.";
    /// Nobody scanned the codes.
    ErrorQrExpired = "The code expired.";
    /// The number was not typed in time, or the phone gave up.
    ErrorQrNumberExpired = "That took too long, or it was cancelled.";

    /// Account: the row that signs a phone in.
    AddPhone = "Add a phone";
    /// Its first step.
    AddPhonePassword = "Your password first, so nobody else can add a phone here.";
    /// The password field's label.
    AddPhonePasswordLabel = "Your password";
    /// Sends the password.
    AddPhoneShow = "Show the code";
    /// The heading beside the code.
    AddPhoneScan = "Scan this with your new phone";
    /// What to do with the code.
    AddPhoneSteps =
        "Open OwnCord on the phone and tap {button} on its sign-in screen. The server address comes with it.";
    /// How long the code can be scanned.
    AddPhoneLeft = "Works once, for {left} more";
    /// In place of the code.
    AddPhoneCovered =
        "The code is hidden while OwnCord is in the background or streamer mode is on.";
    /// No phone can reach this server.
    AddPhoneOnlyHere =
        "This app is connected to {host}, which a phone cannot reach. Sign in here with the server's own address first.";
    /// The heading over the number field.
    AddPhoneNumber = "Which number does the phone show?";
    /// Who scanned the code.
    AddPhoneDevice = "{device} at {ip} wants to sign in to your account.";
    /// The app on a phone, as {device}.
    AddPhoneApp = "OwnCord app";
    /// Under it.
    AddPhoneNotYours = "Not your phone? Choose Refuse.";
    /// In the empty number field.
    AddPhoneNumberHint = "00";
    /// The number field is not two digits.
    AddPhoneNumberInvalid = "Enter the two digits the phone shows.";
    /// Sends the number.
    AddPhoneApprove = "Sign the phone in";
    /// Ends the request.
    AddPhoneRefuse = "Refuse";
    /// The number was right.
    AddPhoneFinishing = "Waiting for your phone…";
    /// The phone is in.
    AddPhoneDone = "Your phone is signed in.";
    /// No answer to the password.
    AddPhoneCodeFailed = "Could not get a code. Try again.";
    /// No answer to the number.
    AddPhoneFailed = "Could not sign the phone in. Try again.";
}
