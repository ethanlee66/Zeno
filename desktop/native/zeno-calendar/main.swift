// zeno-calendar — headless, read-only EventKit helper for Zeno.
// Commands (single JSON object to stdout; handled errors exit 0):
//   zeno-calendar status | request | events --from <ISO> --to <ISO>
import EventKit
import Foundation

let maxEvents = 500
let requestTimeoutSeconds: Double = 300

func emit(_ obj: [String: Any]) {
    let data = (try? JSONSerialization.data(withJSONObject: obj, options: [.sortedKeys]))
        ?? Data("{\"ok\":false,\"error\":\"json encode failed\"}".utf8)
    FileHandle.standardOutput.write(data)
    FileHandle.standardOutput.write(Data("\n".utf8))
}

func fail(_ message: String) -> Never {
    emit(["ok": false, "error": message, "permission": permissionString()])
    exit(0)
}

func permissionString() -> String {
    let status = EKEventStore.authorizationStatus(for: .event)
    switch status {
    case .notDetermined: return "not_determined"
    case .restricted: return "restricted"
    case .denied: return "denied"
    default: break
    }
    if #available(macOS 14.0, *) {
        if status == .fullAccess { return "granted" }
        if status == .writeOnly { return "denied" }
    }
    return status.rawValue == 3 ? "granted" : "denied"
}

func requestAccess(store: EKEventStore) {
    let sem = DispatchSemaphore(value: 0)
    var requestError: Error?
    let done: (Bool, Error?) -> Void = { _, err in requestError = err; sem.signal() }
    if #available(macOS 14.0, *) { store.requestFullAccessToEvents(completion: done) }
    else { store.requestAccess(to: .event, completion: done) }
    let deadline = Date().addingTimeInterval(requestTimeoutSeconds)
    while sem.wait(timeout: .now()) == .timedOut {
        if Date() > deadline { fail("timed out waiting for calendar permission answer") }
        RunLoop.current.run(mode: .default, before: Date().addingTimeInterval(0.1))
    }
    if let err = requestError { fail("permission request failed: \(err.localizedDescription)") }
}

func parseISO(_ raw: String) -> (date: Date, dateOnly: Bool)? {
    let s = raw.trimmingCharacters(in: .whitespaces)
    if s.isEmpty { return nil }
    if s.count == 10, s.range(of: #"^\d{4}-\d{2}-\d{2}$"#, options: .regularExpression) != nil {
        let f = DateFormatter()
        f.locale = Locale(identifier: "en_US_POSIX")
        f.timeZone = TimeZone.current
        f.dateFormat = "yyyy-MM-dd"
        return f.date(from: s).map { ($0, true) }
    }
    let iso = ISO8601DateFormatter()
    for opts: ISO8601DateFormatter.Options in [[.withInternetDateTime], [.withInternetDateTime, .withFractionalSeconds]] {
        iso.formatOptions = opts
        if let d = iso.date(from: s) { return (d, false) }
    }
    return nil
}

let outputFormatter: ISO8601DateFormatter = {
    let f = ISO8601DateFormatter()
    f.formatOptions = [.withInternetDateTime]
    f.timeZone = TimeZone.current
    return f
}()

func argValue(_ args: [String], _ name: String) -> String? {
    args.firstIndex(of: name).flatMap { $0 + 1 < args.count ? args[$0 + 1] : nil }
}

func runEvents(_ args: [String]) {
    guard let fromRaw = argValue(args, "--from"), let toRaw = argValue(args, "--to") else {
        fail("usage: zeno-calendar events --from <ISO> --to <ISO>")
    }
    guard let from = parseISO(fromRaw) else { fail("invalid --from: \(fromRaw)") }
    guard let toParsed = parseISO(toRaw) else { fail("invalid --to: \(toRaw)") }
    let to = toParsed.dateOnly
        ? (Calendar.current.date(byAdding: .day, value: 1, to: toParsed.date) ?? toParsed.date)
        : toParsed.date
    if to <= from.date { fail("--to must be after --from") }
    if to.timeIntervalSince(from.date) > 366 * 24 * 3600 * 4 { fail("range too large (max 4 years)") }
    if permissionString() != "granted" { fail("calendar access not granted") }

    let store = EKEventStore()
    let predicate = store.predicateForEvents(withStart: from.date, end: to, calendars: nil)
    let events = store.events(matching: predicate).sorted {
        $0.startDate != $1.startDate ? $0.startDate < $1.startDate : ($0.title ?? "") < ($1.title ?? "")
    }
    let out: [[String: Any]] = events.prefix(maxEvents).map { ev in
        ["title": ev.title ?? "", "start": outputFormatter.string(from: ev.startDate),
         "end": outputFormatter.string(from: ev.endDate), "all_day": ev.isAllDay,
         "calendar": ev.calendar?.title ?? "", "location": ev.location ?? ""]
    }
    var result: [String: Any] = ["ok": true, "events": out]
    if events.count > maxEvents { result["truncated"] = true }
    emit(result)
}

let args = Array(CommandLine.arguments.dropFirst())
switch args.first {
case "status": emit(["ok": true, "permission": permissionString()])
case "request":
    if permissionString() == "not_determined" { requestAccess(store: EKEventStore()) }
    emit(["ok": true, "permission": permissionString()])
case "events": runEvents(Array(args.dropFirst()))
default: fail("usage: zeno-calendar status|request|events --from <ISO> --to <ISO>")
}
exit(0)
