//! Category select options for the settings UI (upstream
//! `NewznabCategoryFieldOptionsConverter.cs`, used by the
//! `newznabCategories` provider action).

use serde::{Deserialize, Serialize};

use super::capabilities::NewznabCategory;

/// A select option (upstream `FieldSelectOption<int>`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CategoryFieldSelectOption {
    pub value: i32,
    pub name: String,
    pub hint: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parent_value: Option<i32>,
}

fn default_categories() -> Vec<NewznabCategory> {
    let sub = |id: i32, name: &str| NewznabCategory {
        id,
        name: name.to_string(),
        ..NewznabCategory::default()
    };
    vec![NewznabCategory {
        id: 5000,
        name: "TV".into(),
        description: String::new(),
        subcategories: vec![
            sub(5070, "Anime"),
            sub(5080, "Documentary"),
            sub(5020, "Foreign"),
            sub(5040, "HD"),
            sub(5045, "UHD"),
            sub(5050, "Other"),
            sub(5030, "SD"),
            sub(5060, "Sport"),
            sub(5010, "WEB-DL"),
        ],
    }]
}

/// Select options for `categories`, or the default Newznab TV categories
/// when they could not be fetched (`None`).
pub fn category_field_select_options(
    categories: Option<&[NewznabCategory]>,
) -> Vec<CategoryFieldSelectOption> {
    // Not relevant for Sonarr.
    const IGNORE: &[i32] = &[1000, 3000, 4000, 6000, 7000];
    // Maybe relevant for specific users.
    const UNIMPORTANT: &[i32] = &[0, 2000];

    let defaults;
    let categories = match categories {
        Some(c) => c,
        None => {
            defaults = default_categories();
            &defaults
        }
    };

    let mut sorted: Vec<&NewznabCategory> = categories
        .iter()
        .filter(|c| !IGNORE.contains(&c.id))
        .collect();
    sorted.sort_by_key(|c| (UNIMPORTANT.contains(&c.id), c.id));

    let mut result = Vec::new();
    for category in sorted {
        result.push(CategoryFieldSelectOption {
            value: category.id,
            name: category.name.clone(),
            hint: format!("({})", category.id),
            parent_value: None,
        });

        let mut subs: Vec<&NewznabCategory> = category.subcategories.iter().collect();
        subs.sort_by_key(|c| c.id);
        for sub in subs {
            result.push(CategoryFieldSelectOption {
                value: sub.id,
                name: sub.name.clone(),
                hint: format!("({})", sub.id),
                parent_value: Some(category.id),
            });
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_options_are_sorted() {
        let options = category_field_select_options(None);
        assert_eq!(options[0].value, 5000);
        assert_eq!(options[1].value, 5010);
        assert_eq!(options[1].parent_value, Some(5000));
        assert_eq!(options.len(), 10);
    }

    #[test]
    fn ignores_and_orders_categories() {
        let cats = vec![
            NewznabCategory {
                id: 2000,
                name: "Movies".into(),
                ..Default::default()
            },
            NewznabCategory {
                id: 7000,
                name: "Other".into(),
                ..Default::default()
            },
            NewznabCategory {
                id: 5000,
                name: "TV".into(),
                ..Default::default()
            },
        ];
        let options = category_field_select_options(Some(&cats));
        let ids: Vec<i32> = options.iter().map(|o| o.value).collect();
        assert_eq!(ids, vec![5000, 2000]);
    }
}
