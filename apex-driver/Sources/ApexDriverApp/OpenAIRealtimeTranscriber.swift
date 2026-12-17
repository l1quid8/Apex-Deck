import Foundation

// VERIFY-LIVE: every wire name in this file follows the OpenAI Realtime *transcription*
// session docs (wss .../v1/realtime?intent=transcription, `transcription_session.update`,
// `input_audio_buffer.{append,commit,clear}`, `conversation.item.input_audio_transcription.
// {delta,completed}`). Confirm against the live API with a real ephemeral client secret.
// Also VERIFY-LIVE: the session requires pcm16 at 24 kHz (we resample from 16 kHz).

struct OpenAIRealtimeCodec: CloudVoiceCodec {
    static let model = "gpt-4o-transcribe"
    var provider: CloudProvider { .openai }
    /// OpenAI's `pcm16` input format is 24 kHz mono.
    var sampleRate: Int { 24_000 }

    func connection(token: String) -> CloudConnection {
        CloudConnection(
            url: URL(string: "wss://api.openai.com/v1/realtime?intent=transcription")!,
            headers: ["Authorization": "Bearer \(token)", "OpenAI-Beta": "realtime=v1"])
    }

    func setupMessages() -> [String] {
        // Local VAD decides turns, so server VAD is off and we commit explicitly.
        [json(["type": "transcription_session.update",
               "session": ["input_audio_format": "pcm16",
                           "input_audio_transcription": ["model": Self.model],
                           "turn_detection": NSNull()] as [String: Any]])]
    }

    func audioMessage(pcm: Data) -> String {
        json(["type": "input_audio_buffer.append", "audio": pcm.base64EncodedString()])
    }
    func speechStartMessages() -> [String] { [] }
    func speechEndMessages() -> [String] { [json(["type": "input_audio_buffer.commit"])] }
    func clearMessages() -> [String] { [json(["type": "input_audio_buffer.clear"])] }

    func decode(_ text: String) -> [ProviderTranscriptEvent] {
        guard let obj = parseObject(text), let type = obj["type"] as? String else { return [] }
        switch type {
        case "conversation.item.input_audio_transcription.delta":
            if let d = obj["delta"] as? String, !d.isEmpty { return [.delta(d)] }
            return []
        case "conversation.item.input_audio_transcription.completed":
            return [.completed(obj["transcript"] as? String)]
        case "error", "conversation.item.input_audio_transcription.failed":
            return [.failed]
        default:
            return []
        }
    }
}
