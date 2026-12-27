// zeno-speech — headless on-device speech-to-text helper for Zeno (macOS 26 SpeechTranscriber).
// Commands (single JSON object to stdout):
//   zeno-speech status | prepare <locale> | transcribe <locale> <file>
// Exit codes: 0 ok, 1 failure, 2 unsupported locale, 3 unavailable, 4 language not installed, 64 usage.
// Failures print one line to stderr, never transcript text.
//
// The engine is adapted from t3code's native/apple-speech (MIT), itself adapted from
// @react-native-ai/apple (MIT, Callstack).
import AVFoundation
import Foundation
import Speech

struct Failure: Error {
    let code: Int32
    let message: String
    static let unavailable = Failure(code: 3, message: "on-device speech transcription is not available")
}

func emit(_ obj: [String: Any]) throws {
    FileHandle.standardOutput.write(try JSONSerialization.data(withJSONObject: obj, options: [.sortedKeys]))
    FileHandle.standardOutput.write(Data("\n".utf8))
}

func emitUnavailable() throws {
    try emit(["available": false, "installed": [String](), "supported": [String]()])
}

func fail(_ code: Int32, _ message: String) -> Never {
    let line = message.split(whereSeparator: \.isNewline).joined(separator: " ")
    FileHandle.standardError.write(Data((line + "\n").utf8))
    exit(code)
}

@available(macOS 26, *)
enum Engine {
    static func status() async throws {
        guard SpeechTranscriber.isAvailable else { return try emitUnavailable() }
        try emit([
            "available": true,
            "installed": await SpeechTranscriber.installedLocales.map { $0.identifier(.bcp47) }.sorted(),
            "supported": await SpeechTranscriber.supportedLocales.map { $0.identifier(.bcp47) }.sorted(),
        ])
    }

    static func resolve(_ identifier: String) async throws -> Locale {
        guard SpeechTranscriber.isAvailable else { throw Failure.unavailable }
        guard let locale = await SpeechTranscriber.supportedLocale(equivalentTo: Locale(identifier: identifier)) else {
            throw Failure(code: 2, message: "locale not supported: \(identifier)")
        }
        return locale
    }

    // AssetInventory.status reports `.supported` even for a language that is installed and works.
    static func isInstalled(_ locale: Locale) async -> Bool {
        let id = locale.identifier(.bcp47)
        return await SpeechTranscriber.installedLocales.contains { $0.identifier(.bcp47) == id }
    }

    static func prepare(_ identifier: String) async throws {
        let locale = try await resolve(identifier)
        if await !isInstalled(locale) {
            let transcriber = SpeechTranscriber(locale: locale, preset: .transcription)
            if let request = try await AssetInventory.assetInstallationRequest(supporting: [transcriber]) {
                try await request.downloadAndInstall()
            }
        }
        try emit(["locale": locale.identifier(.bcp47)])
    }

    static func transcribe(_ identifier: String, _ file: URL) async throws {
        let locale = try await resolve(identifier)
        // Without the language, the analyzer fails with a misleading "Audio format is not supported".
        guard await isInstalled(locale) else {
            throw Failure(code: 4, message: "language not installed: \(locale.identifier(.bcp47))")
        }
        let audio = try AVAudioFile(forReading: file)
        let transcriber = SpeechTranscriber(locale: locale, preset: .transcription)
        let analyzer = SpeechAnalyzer(modules: [transcriber])
        // Segments carry their own spacing.
        let collector = Task { () throws -> String in
            var text = ""
            for try await result in transcriber.results { text += String(result.text.characters) }
            return text
        }
        do {
            if let end = try await analyzer.analyzeSequence(from: audio) {
                try await analyzer.finalizeAndFinish(through: end)
            } else {
                await analyzer.cancelAndFinishNow()
            }
            try emit(["text": try await collector.value.trimmingCharacters(in: .whitespacesAndNewlines)])
        } catch {
            collector.cancel()
            await analyzer.cancelAndFinishNow()
            throw error
        }
    }
}

@main
struct ZenoSpeech {
    static func main() async {
        let args = Array(CommandLine.arguments.dropFirst())
        do {
            guard #available(macOS 26, *) else {
                if args == ["status"] { return try emitUnavailable() }
                throw Failure.unavailable
            }
            switch (args.first, args.count) {
            case ("status", 1): try await Engine.status()
            case ("prepare", 2): try await Engine.prepare(args[1])
            case ("transcribe", 3): try await Engine.transcribe(args[1], URL(fileURLWithPath: args[2]))
            default: fail(64, "usage: zeno-speech status | prepare <locale> | transcribe <locale> <file>")
            }
        } catch let error as Failure {
            fail(error.code, error.message)
        } catch {
            fail(1, error.localizedDescription)
        }
    }
}
