// words <picture>   prints the text in a picture
import Vision
import AppKit
let i = NSImage(contentsOfFile: CommandLine.arguments[1])!.cgImage(forProposedRect: nil, context: nil, hints: nil)!
let r = VNRecognizeTextRequest(); r.recognitionLevel = .accurate; r.usesLanguageCorrection = true
try! VNImageRequestHandler(cgImage: i).perform([r]); for o in r.results ?? [] { print(o.topCandidates(1)[0].string) }
