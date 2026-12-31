import Foundation

/// Stands in for the Easy Connect bridge, which these checks never use.
public final class TailcatbridgeDial {
    public func addAddress(_ address: String?) {}
    public func setStagger(_ ms: Int) {}
    public func start(_ remotePort: Int, ret0_ port: UnsafeMutablePointer<Int>?) throws { throw CocoaError(.featureUnsupported) }
    public func cancel() {}
    public func reused() -> Bool { false }
    public func address() -> Int { 0 }
}

public func TailcatbridgeNewDial(_ id: String?) -> TailcatbridgeDial? { nil }
public func TailcatbridgeLastError(_ id: String?) -> String { "" }
