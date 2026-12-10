// x86perm: a permission prompt whose app goes away (tests/ax/perm_e2e.py). On launch it logs the current authorization
// ("X86TEST x86perm status PASS location=<n>", CLAuthorizationStatus: 0 not determined, 2 denied, 4 when in use) and
// asks for it (requestWhenInUseAuthorization: the system's location prompt), then logs every change. Launch argument
// "contacts": the same for Contacts (CNAuthorizationStatus) instead of Core Location. "notify": notification
// permission (UNUserNotificationCenter requestAuthorization) 3 s after launch ("notify:<s>": s seconds), as a game asks
// at startup (issue #231);
// the label then shows "notify=<UNAuthorizationStatus> tick=<n> <scene activation state>", the tick counting every
// second on the main thread, so a suspended app is told from a running one by its tick.
import Contacts
import CoreLocation
import UIKit
import UserNotifications

final class VC: UIViewController, CLLocationManagerDelegate {
    let lm = CLLocationManager()
    let label = UILabel()
    let contacts = CommandLine.arguments.contains("contacts")
    let notify = CommandLine.arguments.contains { $0 == "notify" || $0.hasPrefix("notify:") }
    let delay = CommandLine.arguments.compactMap { $0.hasPrefix("notify:") ? Double($0.dropFirst(7)) : nil }.first ?? 3
    var tick = 0
    var note = "notify=0"

    override func viewDidLoad() {
        super.viewDidLoad()
        view.backgroundColor = .systemBackground
        label.numberOfLines = 0
        label.textAlignment = .center
        label.translatesAutoresizingMaskIntoConstraints = false
        view.addSubview(label)
        NSLayoutConstraint.activate([label.centerXAnchor.constraint(equalTo: view.centerXAnchor),
                                     label.centerYAnchor.constraint(equalTo: view.centerYAnchor),
                                     label.widthAnchor.constraint(equalTo: view.widthAnchor, constant: -48)])
        if notify {
            Timer.scheduledTimer(withTimeInterval: 1, repeats: true) { [weak self] _ in
                guard let self else { return }
                self.tick += 1
                self.label.text = "x86perm\n\(self.note) tick=\(self.tick) \(self.activation())"
                if self.tick % 5 == 0 { X86Test.log("tick", true, "\(self.tick) \(self.activation())") }
            }
            DispatchQueue.main.asyncAfter(deadline: .now() + delay) {
                X86Test.log("asking", true, self.activation())
                UNUserNotificationCenter.current().requestAuthorization(options: [.alert, .sound, .badge]) { ok, _ in
                    UNUserNotificationCenter.current().getNotificationSettings { st in
                        DispatchQueue.main.async {
                            self.note = "notify=\(st.authorizationStatus.rawValue) granted=\(ok)"
                            self.show(self.note)
                        }
                    }
                }
            }
            show(note)
        } else if contacts {
            let s = CNContactStore.authorizationStatus(for: .contacts)
            show("contacts=\(s.rawValue)")
            CNContactStore().requestAccess(for: .contacts) { ok, err in
                DispatchQueue.main.async {
                    self.show("contacts=\(CNContactStore.authorizationStatus(for: .contacts).rawValue) granted=\(ok)\(err.map { " \($0.localizedDescription)" } ?? "")")
                }
            }
        } else {
            lm.delegate = self   // locationManagerDidChangeAuthorization reports the initial status too
            show("location=\(lm.authorizationStatus.rawValue)")
            lm.requestWhenInUseAuthorization()
        }
    }

    func show(_ s: String) {
        label.text = "x86perm\n\(s)"
        X86Test.log("status", true, s)
    }

    func activation() -> String {
        switch view.window?.windowScene?.activationState {
        case .foregroundActive: return "active"
        case .foregroundInactive: return "inactive"
        case .background: return "background"
        default: return "unattached"
        }
    }

    func locationManagerDidChangeAuthorization(_ manager: CLLocationManager) {
        show("location=\(manager.authorizationStatus.rawValue) changed")
    }
}

final class SceneDelegate: UIResponder, UIWindowSceneDelegate {
    var window: UIWindow?
    func scene(_ scene: UIScene, willConnectTo session: UISceneSession, options: UIScene.ConnectionOptions) {
        guard let ws = scene as? UIWindowScene else { return }
        let w = UIWindow(windowScene: ws)
        w.rootViewController = VC()
        w.makeKeyAndVisible()
        window = w
    }
    // notify: every activation change, logged (Apple: the notification prompt makes the app inactive, not background)
    func sceneWillResignActive(_ scene: UIScene) { X86Test.log("scene", true, "resign active") }
    func sceneDidBecomeActive(_ scene: UIScene) { X86Test.log("scene", true, "active") }
    func sceneDidEnterBackground(_ scene: UIScene) { X86Test.log("scene", true, "background") }
    func sceneWillEnterForeground(_ scene: UIScene) { X86Test.log("scene", true, "foreground") }
}

@main
final class AppDelegate: UIResponder, UIApplicationDelegate {
    func application(_ application: UIApplication, didFinishLaunchingWithOptions launchOptions: [UIApplication.LaunchOptionsKey: Any]?) -> Bool {
        X86Test.reset()
        return true
    }
    func application(_ application: UIApplication, configurationForConnecting s: UISceneSession, options: UIScene.ConnectionOptions) -> UISceneConfiguration {
        let c = UISceneConfiguration(name: nil, sessionRole: s.role)
        c.delegateClass = SceneDelegate.self
        return c
    }
}
