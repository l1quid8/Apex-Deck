import Foundation

// VERIFY-LIVE: Gemini Live wire shape (BidiGenerateContentConstrained with `access_token`,
// `setup.inputAudioTranscription`, manual `activityStart`/`activityEnd` with automatic
// activity detection disabled, `serverContent.inputTranscription.text`, `turnComplete`).
// Also VERIFY-LIVE: whether the chosen Live model accepts a transcription-only setup
// (we request AUDIO modality because native-audio models require it and ignore the reply),
// and that ephemeral tokens work on the `access_token` query parameter.
// Gemini has no input-buffer-clear message, so `clearMessages` is empty: on mute/epoch
// change the route drops every later callback for the old epoch instead.

struct GeminiLiveCodec: CloudVoiceCodec {
    static let model = "models/gemini-live-2.5-flash-preview"
    var provider: CloudProvider { .gemini }
    var sampleRate: Int { 16_000 }

    func connection(token: String) -> CloudConnection {
        var comps = URLComponents(string:
            "wss://generativelanguage.googleapis.com/ws/google.ai.generativelanguage.v1alpha.GenerativeService.BidiGenerateContentConstrained")!
        comps.queryItems = [URLQueryItem(name: "access_token", value: token)]
        return CloudConnection(url: comps.url!, headers: [:])
    }

    func setupMessages() -> [String] {
        [json(["setup": [
            "model": Self.model,
            "generationConfig": ["responseModalities": ["AUDIO"]],
            "inputAudioTranscription": [String: Any](),
            "realtimeInputConfig": ["automaticActivityDetection": ["disabled": true]],
        ] as [String: Any]])]
    }

    func audioMessage(pcm: Data) -> String {
        json(["realtimeInput": ["audio": ["data": pcm.base64EncodedString(),
                                          "mimeType": "audio/pcm;rate=16000"]]])
    }
    func speechStartMessages() -> [String] { [json(["realtimeInput": ["activityStart": [String: Any]()]])] }
    func speechEndMessages() -> [String] { [json(["realtimeInput": ["activityEnd": [String: Any]()]])] }
    func clearMessages() -> [String] { [] }

    func decode(_ text: String) -> [ProviderTranscriptEvent] {
        guard let obj = parseObject(text) else { return [] }
        if obj["error"] != nil { return [.failed] }
        guard let content = obj["serverContent"] as? [String: Any] else { return [] }
        var out: [ProviderTranscriptEvent] = []
        if let t = (content["inputTranscription"] as? [String: Any])?["text"] as? String, !t.isEmpty {
            out.append(.delta(t))
        }
        if content["turnComplete"] as? Bool == true { out.append(.completed(nil)) }
        return out
    }
}
