import XCTest

// The catalog is drawn in a single Metal surface. Tap it through the system
// rather than injecting Rust actions: this also exercises safe-area translation.
final class NavigationTests: XCTestCase {
    @MainActor
    func testTabsAndKeyboard() throws {
        continueAfterFailure = false
        let app = XCUIApplication()
        app.launchArguments = ["-AppleLanguages", "(en-US)"]
        app.launch()
        let window = app.windows.firstMatch
        XCTAssertTrue(window.waitForExistence(timeout: 15))

        func tap(_ x: CGFloat, _ y: CGFloat) {
            window.coordinate(withNormalizedOffset: CGVector(dx: x, dy: y)).tap()
        }
        func capture(_ name: String) {
            let attachment = XCTAttachment(screenshot: XCUIScreen.main.screenshot())
            attachment.name = name
            attachment.lifetime = .keepAlways
            add(attachment)
        }

        tap(0.38, 0.92) // Search
        tap(0.5, 0.157)
        let alert = app.alerts.firstMatch
        let field = alert.textFields.firstMatch
        XCTAssertTrue(field.waitForExistence(timeout: 8))
        field.tap()
        field.typeText("daft punk")
        capture("Keyboard")
        alert.buttons["Search"].tap()
        XCTAssertTrue(alert.waitForNonExistence(timeout: 8))
        // Reopening the dialog must round-trip the text through Rust even
        // when the music service is offline or returns no search results.
        tap(0.5, 0.157)
        XCTAssertTrue(field.waitForExistence(timeout: 8))
        XCTAssertEqual((field.value as? String)?.lowercased(), "daft punk")
        alert.buttons["Cancel"].tap()
        XCTAssertTrue(alert.waitForNonExistence(timeout: 8))
        tap(0.62, 0.92) // Library
        capture("Library")
        tap(0.85, 0.92) // Queue
        capture("Queue")
        XCTAssertEqual(app.state, .runningForeground)
    }
}
