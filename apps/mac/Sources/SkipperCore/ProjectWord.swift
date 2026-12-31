/// What the app calls a project when it speaks to the user. The code and the server say
/// "project", so another word only has to be changed here.
public enum ProjectWord {
    public static let one = "trip"
    public static let many = "trips"
    /// At the start of a sentence, and in titles.
    public static let capitalOne = "Trip"
    public static let capitalMany = "Trips"
    /// People also search the palette for these.
    public static let alsoCalled = ["Project"]
}
