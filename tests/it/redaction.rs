use prakari::organization::{NewBuilding, NewInstallation, NewUser};

#[test]
fn new_user_debug_redacts_the_password_and_keeps_every_other_field() {
    let user = NewUser {
        name: "Dana",
        login: Some("dana.login"),
        template_key: Some("fd"),
        office_id: Some("office-123"),
        password: Some("secret-user-password"),
    };

    for output in [format!("{user:?}"), format!("{user:#?}")] {
        assert!(!output.contains("secret-user-password"));
        for field in [
            "NewUser",
            "name:",
            "Dana",
            "login:",
            "dana.login",
            "template_key:",
            "fd",
            "office_id:",
            "office-123",
            "password:",
            "<redacted>",
        ] {
            assert!(output.contains(field), "missing {field}: {output}");
        }
    }
}

#[test]
fn new_installation_debug_redacts_the_password_and_keeps_every_other_field() {
    let installation = NewInstallation {
        practice_name: "Main Street Dental",
        building: NewBuilding {
            street: "1 Main Street",
            city: "Denver",
            region: "CO",
            postal_code: "80202",
            timezone: "America/Denver",
        },
        office_name: "Central Office",
        owner_name: "Olive",
        login: "olive.login",
        password: "secret-installation-password",
        also_dentist: true,
        billing_npi: Some("0987654321"),
        tax_id: Some("84-1234567"),
    };

    for output in [format!("{installation:?}"), format!("{installation:#?}")] {
        assert!(!output.contains("secret-installation-password"));
        for field in [
            "NewInstallation",
            "practice_name:",
            "Main Street Dental",
            "building:",
            "NewBuilding",
            "street:",
            "1 Main Street",
            "city:",
            "Denver",
            "region:",
            "CO",
            "postal_code:",
            "80202",
            "timezone:",
            "America/Denver",
            "office_name:",
            "Central Office",
            "owner_name:",
            "Olive",
            "login:",
            "olive.login",
            "password:",
            "<redacted>",
            "also_dentist:",
            "billing_npi:",
            "0987654321",
            "tax_id:",
            "84-1234567",
            "true",
        ] {
            assert!(output.contains(field), "missing {field}: {output}");
        }
    }
}
