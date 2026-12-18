// A live process and a rendered frame aren't enough: a mis-sized Metal surface
// can put the title behind the status bar and crop all four navigation tabs.
import Foundation
import Vision

let request = VNRecognizeTextRequest()
request.recognitionLevel = .accurate
request.recognitionLanguages = ["en-US"]
request.usesLanguageCorrection = false
request.minimumTextHeight = 0.008
try VNImageRequestHandler(url: URL(fileURLWithPath: CommandLine.arguments[1]), options: [:]).perform([request])

// Vision coordinates start at the bottom left. Require multiple visible labels
// but allow for OCR mistakes and adjacent labels grouped into one observation.
let title = CommandLine.arguments.count > 2 ? CommandLine.arguments[2] : "Groova"
var header = false
var tabs = Set<String>()
for observation in request.results ?? [] {
    guard let text = observation.topCandidates(1).first?.string.lowercased() else { continue }
    let box = observation.boundingBox
    if box.minY > 0.78 && box.maxY < 0.95 && text.contains(title.lowercased()) { header = true }
    if box.minY > 0.025 && box.maxY < 0.16 {
        for tab in ["home", "search", "library", "queue"] where text.contains(tab) { tabs.insert(tab) }
    }
}
print("\(title) header below status bar: \(header); visible tabs: \(tabs.sorted())")
if !header || tabs.count < 2 { exit(1) }
