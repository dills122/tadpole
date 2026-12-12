/// Plain words for ending the app-side wait. No claim is made that the helper stopped.
enum SetupWaitWording {
    static let confirmTitle = "Stop waiting for this setup?"
    static let waitingTitle = "Stopped waiting for setup"
    static let confirmation = """
    Tadpole will stop waiting for this run, so you can close Set Up and quit the app.

    The setup program may still be finishing, or it may have stopped. Tadpole cannot tell whether a file is being written, so it will leave the program alone.

    Nothing is undone and no data is lost by stopping this wait. Open Set Up again to see its result or continue from the steps already recorded.
    """
    static let waitingResult = """
    Tadpole stopped waiting for this run. The setup program was left alone because Tadpole cannot tell whether a file is being written. It may still be finishing, or it may have stopped.

    Nothing was undone and no data was lost by stopping this wait.

    You can close Set Up and quit the app. Open Set Up again to see its result. You can continue when this run has ended; finished steps stay recorded.
    """
}
