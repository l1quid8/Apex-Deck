/// Which ApexDriver this is, so an installed one and a dev one beside it are never mistaken.
enum DriverBuild {
    #if APEX_DRIVER_DEV
    static let dev = true
    static let name = "ApexDriver Dev"
    #else
    static let dev = false
    static let name = "ApexDriver"
    #endif
}
