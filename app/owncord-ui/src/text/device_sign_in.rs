//! Signing in with a QR code, both ways.

keys! {
    /// Under Sign in: shows a code for a phone.
    QrSignIn = "Sign in with a QR code";
    /// The heading over the code.
    QrSignInTitle = "Sign in with your phone";
    /// What to do with the code.
    QrSignInSteps = "Open OwnCord on your phone, go to Settings \u{203a} Account and tap Scan QR code.";
    /// The button on the phone, inside the two texts that name it.
    QrScanButton = "Scan QR code";
    /// Under the code: its server and when a new one comes.
    QrSignInRenews = "{server} · new code in {left}";
    /// In place of the code.
    QrSignInCovered = "The code is hidden while streamer mode is on. You can change that in Settings \u{203a} Streamer mode.";
    /// While a code is on its way.
    QrSignInLoading = "Getting a code…";
    /// Back to the form.
    QrSignInUsePassword = "Use a password instead";
    /// The heading over the number.
    QrSignInNumber = "Type this number on your phone";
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
    AddPhonePassword = "The code signs a phone in to your account, so enter your password first.";
    /// The password field's label.
    AddPhonePasswordLabel = "Password";
    /// Sends the password.
    AddPhoneShow = "Continue";
    /// The heading beside the code.
    AddPhoneScan = "Scan this with your new phone";
    /// What to do with the code.
    AddPhoneSteps = "On your phone, open OwnCord and tap Scan QR code on the sign-in screen. It fills in the server and signs you in.";
    /// How long the code can be scanned.
    AddPhoneLeft = "Works once, for {left} more";
    /// In place of the code.
    AddPhoneCovered =
        "The code is hidden while OwnCord is in the background or streamer mode is on.";
    /// No phone can reach this server.
    AddPhoneOnlyHere =
        "This app is connected to {host}, which a phone cannot reach. Sign in here with the server's own address first.";
    /// The heading over the number field.
    AddPhoneNumber = "Number your phone shows";
    /// Who scanned the code.
    AddPhoneDevice = "{device} at {ip} wants to sign in to your account.";
    /// The app on a phone, as {device}.
    AddPhoneApp = "OwnCord app";
    /// Under it.
    AddPhoneNotYours = "Your phone shows no number? Then cancel: someone else used this code.";
    /// In the empty number field.
    AddPhoneNumberHint = "00";
    /// The number field is not two digits.
    AddPhoneNumberInvalid = "Type the two digits your phone shows.";
    /// Sends the number.
    AddPhoneApprove = "Sign in that phone";
    /// Ends the request.
    AddPhoneRefuse = "Cancel";
    /// The number was right.
    AddPhoneFinishing = "Waiting for your phone…";
    /// The phone is in.
    AddPhoneDone = "Your phone is signed in.";
    /// No answer to the password.
    AddPhoneCodeFailed = "Could not get a code. Try again.";
    /// No answer to the number.
    AddPhoneFailed = "Could not sign the phone in. Try again.";

    /// Under the camera's picture.
    ScanHint = "Point the camera at the code on your computer. Only scan a code on a computer in front of you.";
    /// Until there is a picture.
    ScanStarting = "Starting the camera…";
    /// The user said no to the camera.
    ScanDenied =
        "OwnCord may not use the camera. Allow it in your phone's settings and try again.";
    /// There is no picture, for another reason.
    ScanFailed = "The camera could not be started.";
    /// The code is of something else.
    ScanOther = "That is not an OwnCord sign-in code.";
    /// The code has a later form.
    ScanNewer = "That code needs a newer version of this app. Update OwnCord first.";
    /// Opens the camera again.
    ScanAgain = "Scan again";

    /// On the sign-in screen: the code a PC shows to be let in.
    ScanWrongCode = "That code signs a computer in. Sign in on this phone first, then scan it from Settings \u{203a} Account.";
    /// The heading of a sign-in with a scanned code.
    ScannedTitle = "Sign in with your computer";
    /// The code is on its way to its server.
    ScannedContacting = "Contacting {server}…";
    /// The heading over the question whether this is the right account.
    ScannedConfirm = "Sign in as {username}?";
    /// What the question is about.
    ScannedConfirmHint = "On {server}. Continue only if this is your account.";
    /// Yes, it is.
    ScannedContinue = "Continue";
    /// The heading over the number.
    ScannedNumber = "Type this number on your computer";
    /// What the number is for.
    ScannedNumberHint = "Your computer asks for it before it signs this phone in.";
    /// The server does not know the code.
    ScannedUsed = "The code expired or was already used. Show a new one on your computer.";
    /// The server's certificate is not the one in the code.
    ScannedOtherCertificate = "This server shows another certificate than the one in the code, so the sign-in stopped. Someone may be listening in on this network. Try another network, or ask the server owner.";

    /// Account on a phone: the heading of letting a PC in.
    LetInTitle = "Sign in on a computer";
    /// The code a phone scans.
    LetInWrongCode = "That code signs a phone in. Scan the code on the computer's sign-in screen instead.";
    /// The code is on its way.
    LetInChecking = "Checking the code…";
    /// The PC signs in at another server.
    LetInOtherServer = "That computer is signing in to {host}, but this phone is signed in to {server}. Choose the same server on both.";
    /// The server does not know the code.
    LetInUsed = "The code expired or was already used. Scan the new one on that computer.";
    /// No answer to the code.
    LetInFailed = "Could not check the code. Try again.";
    /// Which account the PC gets into.
    LetInAccount = "Signs in as {username} on {server}";
    /// Where the PC is.
    LetInAddress = "Address {ip}";
    /// Over the number field.
    LetInNumber = "Type the number on that computer's screen";
    /// The number field is not two digits.
    LetInNumberInvalid = "Type the two digits that computer shows.";
    /// Under it.
    LetInWarning = "Did someone send you this code? Then cancel. They would get into your account.";
    /// The same, for a PC on another network.
    LetInWarningFar = "That computer is on another network than this phone. Continue only if it is in front of you. If someone sent you this code, cancel: they would get into your account.";
    /// Sends the number.
    LetInApprove = "Sign in that computer";
    /// No answer to the number.
    LetInApproveFailed = "Could not sign that computer in. Try again.";
    /// The number was right.
    LetInFinishing = "Waiting for that computer…";
    /// The PC is in.
    LetInDone = "That computer is signed in.";
}
