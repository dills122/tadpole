import Foundation

/// What a flow that changes the person's Mac or repositories tells the app about itself (swift-arch WP4, ADR-7). The app
/// does not decode a feature's internal phases to decide whether Quit or an update's relaunch must wait: it asks every flow
/// these two questions, and the model of the flow answers from its own state.
///
/// A new mutating flow adopts this protocol and gets a row in the contract table (`UpdateSafetyTests`) before it merges. A
/// read-only flow answers "neither" and needs no conformance.
@MainActor
public protocol MutatingFlow: AnyObject {
    /// Work is running that must not be cut off. Quit is refused and an update's relaunch waits. Reading, previewing and a
    /// dry run are not mutation.
    var mutationInProgress: Bool { get }
    /// The flow's sheet is up. The work may be over, but its outcome is on screen and the person has not closed it, so an
    /// update's relaunch still waits. It does not stop the person's own Quit.
    var outcomeNeedsAcknowledgement: Bool { get }
}
