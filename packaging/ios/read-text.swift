// Prints the texts in a picture, each with its place in percent from the top
// left, for try.sh:  swift read-text.swift <picture>
import AppKit
import Vision

guard CommandLine.arguments.count == 2,
    let picture = NSImage(contentsOfFile: CommandLine.arguments[1]),
    let image = picture.cgImage(forProposedRect: nil, context: nil, hints: nil)
else {
    print("no picture to read")
    exit(1)
}
let request = VNRecognizeTextRequest()
request.recognitionLevel = .accurate
try VNImageRequestHandler(cgImage: image).perform([request])
print("picture \(image.width)x\(image.height)")
for text in request.results ?? [] {
    let box = text.boundingBox
    let (x, y) = (Int(box.minX * 100), Int((1 - box.maxY) * 100))
    print("\(x)%,\(y)% \(text.topCandidates(1).first?.string ?? "")")
}
