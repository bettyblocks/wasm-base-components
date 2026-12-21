wit_bindgen::generate!({ generate_all });

use crate::betty_blocks_types::data_api::data_api::DataApi;
use crate::betty_blocks_types::types::types::{BettyProperty, BettyPropertyMap, BettyPropertyPath};
use crate::exports::betty_blocks_types::crud::crud::{
    BettyModel, BettyPropertyMapping, BettyRecordJson, Guest,
};

#[derive(Debug, PartialEq)]
enum PropertyKind {
    Object,
    BelongsTo,
    HasMany,
    HasAndBelongsToMany,
    String,
    Other(String),
}

impl<T: AsRef<str>> From<T> for PropertyKind {
    fn from(input: T) -> PropertyKind {
        match input.as_ref() {
            "OBJECT" => PropertyKind::Object,
            "BELONGS_TO" => PropertyKind::BelongsTo,
            "HAS_MANY" => PropertyKind::HasMany,
            "HAS_AND_BELONGS_TO_MANY" => PropertyKind::HasAndBelongsToMany,
            "STRING" => PropertyKind::String,
            x => PropertyKind::Other(x.to_string()),
        }
    }
}

#[derive(Eq, PartialEq, Debug)]
struct GraphQL {
    name: String,
    gql: String,
}

fn capitalize_first_letter(mut s: String) -> String {
    if let Some(r) = s.get_mut(0..1) {
        r.make_ascii_uppercase();
    }
    s
}

fn is_record(value: &serde_json::Value) -> bool {
    match value {
        serde_json::Value::Object(map) => !map.is_empty() && map.contains_key("id"),
        _ => false,
    }
}

fn is_file_value(value: Option<&serde_json::Value>) -> bool {
    matches!(value, Some(serde_json::Value::Object(map)) if !map.is_empty() && !map.contains_key("id"))
}

fn is_collection(value: &serde_json::Value) -> bool {
    as_collection(value).is_some()
}

fn as_collection(value: &serde_json::Value) -> Option<&Vec<serde_json::Value>> {
    match value {
        serde_json::Value::Array(arr) if arr.first().map(is_record).unwrap_or(false) => Some(arr),
        serde_json::Value::Array(arr) if arr.is_empty() => Some(arr),
        _ => None,
    }
}

fn convert_object_to_graphql(field: &str, data: &serde_json::Value) -> String {
    match data {
        serde_json::Value::Object(object) if !object.is_empty() && object.contains_key("id") => {
            object_to_graphql_query(field, object)
        }
        serde_json::Value::Array(arr) if arr.first().map(is_record).unwrap_or(false) => {
            // NOTE:
            // The assumption is that the first object in the array has the same keys as the other
            // objects in the array. This assumption is checked in the data-api.
            let first_object = arr
                .first()
                .expect("this always exists, it is checked in guard")
                .as_object()
                .expect("this always is an object, it is checked in guard");

            object_to_graphql_query(field, first_object)
        }
        // A non-empty object without an `id` is not a relation, it is a file or
        // image value (e.g. `{ "url": .., "name": .. }`). Those types have no `id`
        // field, so select the property by name like a top-level file property.
        serde_json::Value::Object(object) if !object.is_empty() => field.to_string(),
        // Same for an array of such values (a multi file or image property).
        serde_json::Value::Array(arr) if is_file_value(arr.first()) => field.to_string(),
        // Empty objects or arrays without a usable record shape still represent a
        // relation in GraphQL and therefore need a subselection. Fall back to
        // `field { id }` so the query stays valid.
        serde_json::Value::Object(_) | serde_json::Value::Array(_) => id_fragment(field),
        _ => field.to_string(),
    }
}

fn object_to_graphql_query(
    field: &str,
    object: &serde_json::Map<String, serde_json::Value>,
) -> String {
    format!(
        "{field} {{ {} }}",
        object
            .iter()
            .map(|(key, val)| convert_object_to_graphql(key, val,))
            .collect::<Vec<_>>()
            .join("\n")
    )
}

fn parse_json_or_string(value: &str) -> serde_json::Value {
    serde_json::from_str(value).unwrap_or_else(|_| serde_json::Value::String(value.to_string()))
}

fn parse_property_value(value: Option<&str>) -> Option<serde_json::Value> {
    value.map(parse_json_or_string)
}

fn object_fields_str(object_fields: &Option<Vec<BettyProperty>>) -> String {
    object_fields.as_ref().map_or("".to_string(), |fields| {
        fields
            .iter()
            .map(|f| f.name.to_string())
            .collect::<Vec<_>>()
            .join("\n")
    })
}

fn id_fragment(name: &str) -> String {
    format!("{name} {{ id\n }}",)
}

fn get_query_fields(property_map: BettyPropertyMapping) -> String {
    property_map
        .iter()
        .map(|property: &BettyPropertyMap| {
            assert!(property.key.len() == 1, "Currently the builder doesn't support nested assignments, so we also take the first one");
            let BettyPropertyPath {
                name,
                kind,
                object_fields,
            } = property.key.first().unwrap();

            let kind = PropertyKind::from(kind);

            let property_json = parse_property_value(property.value.as_deref());

            match kind {
                PropertyKind::Object => {
                    format!("{name} {{ {} }}", object_fields_str(object_fields))
                }
                PropertyKind::BelongsTo if property_json.is_some() => {
                    let property_json = property_json.as_ref().expect("is always some");
                    if is_record(property_json) {
                        return convert_object_to_graphql(name, property_json);
                    }

                    id_fragment(name)
                }
                PropertyKind::HasMany | PropertyKind::HasAndBelongsToMany
                    if property_json.is_some() =>
                {
                    let property_json = property_json.as_ref().expect("is always some");
                    if is_collection(property_json) {
                        return convert_object_to_graphql(name, property_json);
                    }
                    id_fragment(name)
                }
                PropertyKind::BelongsTo
                | PropertyKind::HasMany
                | PropertyKind::HasAndBelongsToMany
                    if property_json.is_none() =>
                {
                    id_fragment(name)
                }
                _ => name.to_string(),
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn parse_to_gql_fragment(model_name: &str, property_map: BettyPropertyMapping) -> GraphQL {
    if model_name.is_empty() {
        return GraphQL {
            name: "".to_string(),
            gql: "".to_string(),
        };
    }

    GraphQL {
        name: format!("{}Fields", model_name.to_lowercase()),
        gql: format!(
            "fragment {}Fields on {} {{id {} }}",
            model_name.to_lowercase(),
            capitalize_first_letter(model_name.to_string()),
            get_query_fields(property_map)
        ),
    }
}

fn get_assigned_value(kind: &PropertyKind, value: serde_json::Value) -> serde_json::Value {
    match kind {
        PropertyKind::BelongsTo => as_id_reference(record_id_or_value(value)),
        PropertyKind::HasMany | PropertyKind::HasAndBelongsToMany => {
            if let serde_json::Value::Array(items) = value {
                let record_ids: Vec<_> = items.into_iter().map(record_id_or_value).collect();
                return serde_json::json!({ "id": record_ids });
            }
            value
        }
        _ => value,
    }
}

fn record_id_or_value(value: serde_json::Value) -> serde_json::Value {
    if is_record(&value) {
        return value
            .get("id")
            .expect("always contains id, checked in is_record")
            .to_owned();
    }
    value
}

fn as_id_reference(value: serde_json::Value) -> serde_json::Value {
    if is_id(&value) {
        serde_json::json!({ "id": value })
    } else {
        value
    }
}

fn is_id(value: &serde_json::Value) -> bool {
    match value {
        serde_json::Value::Number(_) => true,
        serde_json::Value::String(text) => !text.is_empty(),
        _ => false,
    }
}

fn parse_assigned_properties(property_map: BettyPropertyMapping) -> serde_json::Value {
    let mut result = serde_json::Map::new();
    property_map.iter().for_each(|property: &BettyPropertyMap| {
        assert!(property.key.len() == 1, "Currently the builder doesn't support nested assignments, so we also take the first one");
        let BettyPropertyPath { name, kind, .. } = property.key.first().unwrap();

        let kind = PropertyKind::from(kind);
        let property_json = parse_property_value(property.value.as_deref());

        if let Some(json) = property_json {
            result.insert(
                name.to_string(),
                get_assigned_value(
                    &kind,
                    json,
                ),
            );
        } else {
            result.insert(name.to_string(), serde_json::Value::Null);
        }
    });

    serde_json::Value::Object(result)
}

fn create_fetch_record_query(model_name: &str, query_name: &str, fragment: &GraphQL) -> String {
    let GraphQL { name, gql } = fragment;

    let selection_set: String = if !gql.is_empty() {
        format!("...{name}",)
    } else {
        "id".to_string()
    };

    format!(
        r#"{gql}
        query($where: {model_name}FilterInput) {{
            {query_name}(where: $where) {{
                {selection_set}
            }}
        }}"#,
    )
}

fn fetch_record(
    data_api: &DataApi,
    model_name: &str,
    id: &str,
    fragment: &GraphQL,
) -> Result<BettyRecordJson, String> {
    let query_name = format!("one{model_name}",);
    let query = create_fetch_record_query(model_name, &query_name, fragment);

    let result = data_api.request(
        &query,
        &serde_json::json!(
        {
            "where": {
                "id" : {
                    "eq": id
                },
            },
        })
        .to_string(),
    );

    match result {
        Ok(data) => match serde_json::from_str(&data).unwrap() {
            serde_json::Value::Object(record) => {
                let fetched_record = record
                    .get("data")
                    .ok_or("missing data field".to_string())?
                    .get(&query_name)
                    .ok_or(format!("missing {}", &query_name))?;
                Ok(serde_json::to_string(&fetched_record).unwrap())
            }
            _ => Err("Return type of provider should always be an object".to_string()),
        },
        Err(e) => Err(e),
    }
}

fn format_input_mutation(mutation_name: &str, model_name: &str) -> String {
    format!(
        r#"mutation($input: {model_name}Input, $validationSets: [String]) {{
            {mutation_name}(input: $input, validationSets: $validationSets) {{
                id
            }}
        }}"#,
    )
}

fn format_update_mutation(mutation_name: &str, model_name: &str) -> String {
    format!(
        r#"mutation($id: Int!, $input: {model_name}Input, $validationSets: [String]) {{
            {mutation_name}(id: $id, input: $input, validationSets: $validationSets) {{
                id
            }}
        }}"#,
    )
}

fn format_upsert_mutation(mutation_name: &str, model_name: &str) -> String {
    format!(
        r#"mutation($input: {model_name}Input, $uniqueBy: [String!]!, $validationSets: [String]) {{
            {mutation_name}(input: $input, uniqueBy: $uniqueBy, validationSets: $validationSets) {{
                id
            }}
        }}"#,
    )
}

fn format_delete_mutation(mutation_name: &str) -> String {
    format!(
        r#"mutation($id: Int!) {{
            {mutation_name}(id: $id) {{
                id
            }}
        }}"#,
    )
}

fn parse_id(id: &serde_json::Value) -> Result<String, String> {
    match id {
        serde_json::Value::String(id) => Ok(id.to_string()),
        serde_json::Value::Number(id) => Ok(id.to_string()),
        _ => Err("ID should be a string or number".to_string()),
    }
}

fn get_record_id(gql_result: &str, mutation_name: &str) -> Result<String, String> {
    match parse_json_or_string(gql_result) {
        serde_json::Value::Object(record) => {
            // NOTE:
            // A successfull create/update mutation will always contain an id as string
            let id = record
                .get("data")
                .ok_or("missing data field".to_string())?
                .get(mutation_name)
                .ok_or(format!("missing {}", &mutation_name))?
                .get("id")
                .ok_or("missing id in return".to_string())?;
            Ok(parse_id(id)?)
        }
        _ => Err("Expected result to be an object".to_string()),
    }
}

/// Inside a mass mutate capture the data-api does not send a create mutation but
/// answers it with a negative placeholder id, to be swapped for a reserved id when
/// the capture is applied. Real ids are positive integers or uuids, so a leading
/// `-` is unambiguous.
fn is_pending_id(id: &str) -> bool {
    id.starts_with('-')
}

/// The record as it will exist once the capture is applied: the assigned
/// properties plus the placeholder id. Nothing can be fetched for it yet.
fn pending_record(id: &str, assigned_properties: &serde_json::Value) -> String {
    let mut record = assigned_properties.clone();
    if let serde_json::Value::Object(record) = &mut record {
        record.insert("id".to_string(), serde_json::Value::String(id.to_string()));
    }
    serde_json::to_string(&record).unwrap()
}

fn get_affected_record(
    request_result: &str,
    mutation_name: &str,
    data_api: &DataApi,
    model_name: &str,
    fragment: &GraphQL,
    assigned_properties: &serde_json::Value,
) -> Result<String, String> {
    let id = get_record_id(request_result, mutation_name)?;
    // A captured record does not exist yet; fetching it would cost a round trip
    // per record and return nothing.
    if is_pending_id(&id) {
        return Ok(pending_record(&id, assigned_properties));
    }
    fetch_record(data_api, model_name, &id, fragment)
}

struct CrudComponent {}

impl Guest for CrudComponent {
    fn create(
        data_api: &DataApi,
        model: BettyModel,
        mapping: BettyPropertyMapping,
        validation_sets: Option<Vec<String>>,
    ) -> Result<BettyRecordJson, String> {
        let fragment = parse_to_gql_fragment(&model.name, mapping.clone());

        let assign_properties = parse_assigned_properties(mapping.clone());

        let mutation_name = format!("create{}", model.name);
        let mutation = format_input_mutation(&mutation_name, &model.name);

        let input = serde_json::json!(
            {
                "input": assign_properties,
                "validationSets": validation_sets.unwrap_or_else(|| vec!["default".to_string()]),
            }
        );

        let result = data_api.request(&mutation, &serde_json::to_string(&input).unwrap());

        match result {
            Ok(data) => get_affected_record(
                &data,
                &mutation_name,
                data_api,
                &model.name,
                &fragment,
                &assign_properties,
            ),
            Err(e) => Err(e),
        }
    }

    fn update(
        data_api: &DataApi,
        model: BettyModel,
        record_id: String,
        mapping: BettyPropertyMapping,
        validation_sets: Option<Vec<String>>,
    ) -> Result<BettyRecordJson, String> {
        let fragment = parse_to_gql_fragment(&model.name, mapping.clone());

        let assign_properties = parse_assigned_properties(mapping.clone());

        let mutation_name = format!("update{}", model.name);
        let mutation = format_update_mutation(&mutation_name, &model.name);

        let input = serde_json::json!(
            {
                "id": record_id,
                "input": assign_properties,
                "validationSets": validation_sets.unwrap_or_else(|| vec!["default".to_string()]),
            }
        );

        let result = data_api.request(&mutation, &serde_json::to_string(&input).unwrap());

        match result {
            Ok(data) => get_affected_record(
                &data,
                &mutation_name,
                data_api,
                &model.name,
                &fragment,
                &assign_properties,
            ),
            Err(e) => Err(e),
        }
    }

    fn upsert(
        data_api: &DataApi,
        model: BettyModel,
        mapping: BettyPropertyMapping,
        unique_by: BettyProperty,
        validation_sets: Option<Vec<String>>,
    ) -> Result<BettyRecordJson, String> {
        let fragment = parse_to_gql_fragment(&model.name, mapping.clone());

        let assign_properties = parse_assigned_properties(mapping.clone());

        let mutation_name = format!("upsert{}", model.name);
        let mutation = format_upsert_mutation(&mutation_name, &model.name);

        let input = serde_json::json!(
            {
                "input": assign_properties,
                "uniqueBy": [unique_by.name],
                "validationSets": validation_sets.unwrap_or_else(|| vec!["default".to_string()]),
            }
        );

        let result = data_api.request(&mutation, &serde_json::to_string(&input).unwrap());

        match result {
            Ok(data) => get_affected_record(
                &data,
                &mutation_name,
                data_api,
                &model.name,
                &fragment,
                &assign_properties,
            ),
            Err(e) => Err(e),
        }
    }

    fn delete(data_api: &DataApi, model: BettyModel, record_id: String) -> Result<String, String> {
        let mutation_name = format!("delete{}", model.name);
        let mutation = format_delete_mutation(&mutation_name);
        let input = serde_json::json!(
            {
                "id": record_id,
            }
        );

        let result = data_api.request(&mutation, &serde_json::to_string(&input).unwrap());

        match result {
            Ok(_) => Ok(serde_json::json!({"result": "Record deleted"}).to_string()),
            Err(e) => Err(e),
        }
    }
}

export!(CrudComponent);
// TODO:
// Use mod blocks to scope the function tests
// i.e. a mod block for each function
#[cfg(test)]
mod tests {

    impl GraphQL {
        fn minify(&self) -> Self {
            GraphQL {
                name: self.name.clone(),
                gql: graphql_minify::minify(&self.gql).unwrap(),
            }
        }
    }

    use super::*;

    mod parse_to_gql_fragment {
        use crate::betty_blocks_types::types::types::BettyProperty;
        use serde_json::json;

        use super::*;

        #[test]
        fn returns_task_fragment() {
            let property_map = vec![BettyPropertyMap {
                key: vec![BettyPropertyPath {
                    kind: "STRING".to_string(),
                    name: "name".to_string(),
                    object_fields: None,
                }],
                value: Some("New Task".to_string()),
            }];

            let model_name = "Task";

            let fragment = parse_to_gql_fragment(model_name, property_map);

            assert_eq!(
                fragment.minify(),
                GraphQL {
                    gql: r#"
fragment taskFields on Task {
  id
  name
}"#
                    .to_string(),
                    name: "taskFields".to_string()
                }
                .minify()
            );
        }

        #[test]
        fn returns_task_fragment_with_object_property() {
            let property_map = vec![BettyPropertyMap {
                key: vec![BettyPropertyPath {
                    kind: "OBJECT".to_string(),
                    name: "object".to_string(),
                    object_fields: Some(vec![
                        BettyProperty {
                            name: "uuid".to_string(),
                        },
                        BettyProperty {
                            name: "answer".to_string(),
                        },
                        BettyProperty {
                            name: "score".to_string(),
                        },
                    ]),
                }],
                value: Some("New Task".to_string()),
            }];

            let model_name = "Task";

            let fragment = parse_to_gql_fragment(model_name, property_map);

            assert_eq!(
                fragment.minify(),
                GraphQL {
                    gql: r#"
fragment taskFields on Task {
    id
    object {
        uuid
        answer
        score
    }
}"#
                    .to_string(),
                    name: "taskFields".to_string(),
                }
                .minify()
            );
        }

        #[test]
        fn returns_task_fragment_with_belongs_to_relation() {
            let property_map = vec![BettyPropertyMap {
                key: vec![BettyPropertyPath {
                    kind: "BELONGS_TO".to_string(),
                    name: "model".to_string(),
                    object_fields: None,
                }],
                value: Some(
                    json!({
                        "createdAt": "2023-04-25T10:11:55+02:00",
                        "id": 1,
                        "name": "model",
                        "updatedAt": "2023-04-25T10:24:05+02:00"
                    })
                    .to_string(),
                ),
            }];

            let model_name = "Task";

            let fragment = parse_to_gql_fragment(model_name, property_map);

            assert_eq!(
                fragment.minify(),
                GraphQL {
                    gql: r#"
fragment taskFields on Task {
    id
    model {
        createdAt
        id
        name
        updatedAt
    }
}"#
                    .to_string(),
                    name: "taskFields".to_string(),
                }
                .minify()
            );
        }

        #[test]
        fn returns_task_fragment_with_has_many_relation() {
            let property_map = vec![BettyPropertyMap {
                key: vec![BettyPropertyPath {
                    kind: "HAS_MANY".to_string(),
                    name: "users".to_string(),
                    object_fields: None,
                }],
                value: Some(
                    json!([
                      {
                        "active": true,
                        "casToken": "c530c3f4079a09f7804259002307b5e50c656d52",
                        "createdAt": "2023-02-08T16:48:14+01:00",
                        "developer": true,
                        "email": "test@example.com",
                        "id": 1,
                        "locale": null,
                        "name": "Admin Blocks",
                        "password": "test",
                        "readMetadata": false,
                        "receivesNotifications": true,
                        "updatedAt": "2023-02-08T16:48:14+01:00"
                      }
                    ])
                    .to_string(),
                ),
            }];

            let model_name = "Task";

            let fragment = parse_to_gql_fragment(model_name, property_map);

            assert_eq!(
                fragment.minify(),
                GraphQL {
                    gql: r#"
fragment taskFields on Task {
    id
    users {
        active
        casToken
        createdAt
        developer
        email
        id
        locale
        name
        password
        readMetadata
        receivesNotifications
        updatedAt
    }
}"#
                    .to_string(),
                    name: "taskFields".to_string(),
                }
                .minify()
            );
        }

        #[test]
        fn returns_task_fragment_with_multiple_belongs_to_relations() {
            let property_map = vec![BettyPropertyMap {
                key: vec![BettyPropertyPath {
                    kind: "BELONGS_TO".to_string(),
                    name: "information".to_string(),
                    object_fields: None,
                }],
                value: Some(
                    json!({
                      "createdAt": "2023-04-26T13:12:08+02:00",
                      "id": 1,
                      "name": "fdsfsfd",
                      "updatedAt": "2023-04-26T13:20:57+02:00",
                      "user": {
                        "active": true,
                        "casToken": "c530c3f4079a09f7804259002307b5e50c656d52",
                        "createdAt": "2023-02-08T16:48:14+01:00",
                        "developer": true,
                        "email": "test@example.com",
                        "id": 1,
                        "locale": null,
                        "name": "Admin Blocks",
                        "password": "test",
                        "readMetadata": false,
                        "receivesNotifications": true,
                        "updatedAt": "2023-04-26T13:06:49+02:00"
                      }
                    })
                    .to_string(),
                ),
            }];

            let model_name = "Task";

            let fragment = parse_to_gql_fragment(model_name, property_map);

            assert_eq!(
                fragment.minify(),
                GraphQL {
                    gql: r#"
fragment taskFields on Task {
    id
    information {
        createdAt
        id
        name
        updatedAt
        user {
            active
            casToken
            createdAt
            developer
            email
            id
            locale
            name
            password
            readMetadata
            receivesNotifications
            updatedAt
        }
    }
}"#
                    .to_string(),
                    name: "taskFields".to_string(),
                }
                .minify()
            );
        }

        #[test]
        fn returns_task_fragment_with_nested_belongs_to_relations() {
            let property_map = vec![BettyPropertyMap {
                key: vec![BettyPropertyPath {
                    kind: "BELONGS_TO".to_string(),
                    name: "information".to_string(),
                    object_fields: None,
                }],
                value: Some(
                    json!({
                      "createdAt": "2023-04-26T13:12:08+02:00",
                      "id": 1,
                      "name": "fdsfsfd",
                      "updatedAt": "2023-04-26T13:20:57+02:00",
                      "createdBy": {
                        "active": true,
                        "casToken": "c530c3f4079a09f7804259002307b5e50c656d52",
                        "createdAt": "2023-02-08T16:48:14+01:00",
                        "developer": true,
                        "email": "test@example.com",
                        "id": 1,
                        "locale": null,
                        "name": "Admin Blocks",
                        "password": "test",
                        "readMetadata": false,
                        "receivesNotifications": true,
                        "updatedAt": "2023-04-26T13:06:49+02:00",
                        "department": { "id": 1, "name": "Betty" }
                      }
                    })
                    .to_string(),
                ),
            }];

            let model_name = "Task";

            let fragment = parse_to_gql_fragment(model_name, property_map);

            let expected = r#"fragment taskFields on Task {
  id
  information {
    createdAt
    createdBy {
      active
      casToken
      createdAt
      department {
        id
        name
      }
      developer
      email
      id
      locale
      name
      password
      readMetadata
      receivesNotifications
      updatedAt
    }
    id
    name
    updatedAt
  }
}"#;

            assert_eq!(
                fragment.minify(),
                GraphQL {
                    gql: expected.to_string(),
                    name: "taskFields".to_string()
                }
                .minify()
            );
        }

        #[test]
        fn returns_task_fragment_with_nested_relations_array() {
            let property_map = vec![BettyPropertyMap {
                key: vec![BettyPropertyPath {
                    kind: "BELONGS_TO".to_string(),
                    name: "information".to_string(),
                    object_fields: None,
                }],
                value: Some(
                    json!({
                      "createdAt": "2023-04-26T13:12:08+02:00",
                      "id": 1,
                      "name": "fdsfsfd",
                      "updatedAt": "2023-04-26T13:20:57+02:00",
                      "createdBy": {
                        "active": true,
                        "casToken": "c530c3f4079a09f7804259002307b5e50c656d52",
                        "createdAt": "2023-02-08T16:48:14+01:00",
                        "developer": true,
                        "email": "test@example.com",
                        "id": 1,
                        "locale": null,
                        "name": "Admin Blocks",
                        "password": "test",
                        "readMetadata": false,
                        "receivesNotifications": true,
                        "updatedAt": "2023-04-26T13:06:49+02:00",
                        "department": { "id": 1, "name": "Betty" },
                        "roles": [
                          { "id": 1, "name": "Admin" },
                          { "id": 2, "name": "Developer" }
                        ]
                      }
                    })
                    .to_string(),
                ),
            }];
            let model_name = "Task";

            let fragment = parse_to_gql_fragment(model_name, property_map);

            let expected = r#"
fragment taskFields on Task {
  id
  information {
    createdAt
    createdBy {
      active
      casToken
      createdAt
      department {
        id
        name
      }
      developer
      email
      id
      locale
      name
      password
      readMetadata
      receivesNotifications
      roles {
        id
        name
      }
      updatedAt
    }
    id
    name
    updatedAt
  }
}"#;

            assert_eq!(
                fragment.minify(),
                GraphQL {
                    gql: expected.to_string(),
                    name: "taskFields".to_string()
                }
                .minify()
            );
        }

        #[test]
        fn returns_task_fragment_belongs_to_by_id() {
            let property_map = vec![BettyPropertyMap {
                key: vec![BettyPropertyPath {
                    kind: "BELONGS_TO".to_string(),
                    name: "model".to_string(),
                    object_fields: None,
                }],
                value: Some("1".to_string()),
            }];

            let model_name = "Task";

            let fragment = parse_to_gql_fragment(model_name, property_map);

            assert_eq!(
                fragment.minify(),
                GraphQL {
                    gql: r#"
fragment taskFields on Task {
    id
    model {
        id
    }
}"#
                    .to_string(),
                    name: "taskFields".to_string(),
                }
                .minify()
            );
        }

        #[test]
        fn returns_task_fragment_has_many_by_id() {
            let property_map = vec![BettyPropertyMap {
                key: vec![BettyPropertyPath {
                    kind: "HAS_MANY".to_string(),
                    name: "users".to_string(),
                    object_fields: None,
                }],
                value: None,
            }];
            let model_name = "Task";

            let fragment = parse_to_gql_fragment(model_name, property_map);

            assert_eq!(
                fragment.minify(),
                GraphQL {
                    gql: r#"
fragment taskFields on Task {
    id
    users {
        id
    }
}"#
                    .to_string(),
                    name: "taskFields".to_string(),
                }
                .minify()
            );
        }

        #[test]
        fn returns_task_fragment_has_many_with_empty_array() {
            let property_map = vec![
                BettyPropertyMap {
                    key: vec![BettyPropertyPath {
                        kind: "STRING".to_string(),
                        name: "title".to_string(),
                        object_fields: None,
                    }],
                    value: Some("My Task".to_string()),
                },
                BettyPropertyMap {
                    key: vec![BettyPropertyPath {
                        kind: "HAS_MANY".to_string(),
                        name: "tags".to_string(),
                        object_fields: None,
                    }],
                    value: Some(json!([]).to_string()),
                },
            ];
            let model_name = "Task";

            let fragment = parse_to_gql_fragment(model_name, property_map);

            assert_eq!(
                fragment.minify(),
                GraphQL {
                    gql: r#"
fragment taskFields on Task {
    id
    title
    tags {
        id
    }
}"#
                    .to_string(),
                    name: "taskFields".to_string(),
                }
                .minify()
            );
        }

        #[test]
        fn returns_task_fragment_with_nested_empty_collection() {
            let property_map = vec![BettyPropertyMap {
                key: vec![BettyPropertyPath {
                    kind: "BELONGS_TO".to_string(),
                    name: "user".to_string(),
                    object_fields: None,
                }],
                value: Some(
                    json!({
                        "id": 1,
                        "name": "John",
                        "tags": []
                    })
                    .to_string(),
                ),
            }];

            let model_name = "Task";

            let fragment = parse_to_gql_fragment(model_name, property_map);

            assert_eq!(
                fragment.minify(),
                GraphQL {
                    gql: r#"
fragment taskFields on Task {
    id
    user {
        id
        name
        tags { id }
    }
}"#
                    .to_string(),
                    name: "taskFields".to_string(),
                }
                .minify()
            );
        }

        #[test]
        fn returns_task_fragment_with_nested_empty_record() {
            let property_map = vec![BettyPropertyMap {
                key: vec![BettyPropertyPath {
                    kind: "BELONGS_TO".to_string(),
                    name: "user".to_string(),
                    object_fields: None,
                }],
                value: Some(
                    json!({
                        "id": 1,
                        "name": "John",
                        "team": {}
                    })
                    .to_string(),
                ),
            }];

            let model_name = "Task";

            let fragment = parse_to_gql_fragment(model_name, property_map);

            assert_eq!(
                fragment.minify(),
                GraphQL {
                    gql: r#"
fragment taskFields on Task {
    id
    user {
        id
        name
        team { id }
    }
}"#
                    .to_string(),
                    name: "taskFields".to_string(),
                }
                .minify()
            );
        }

        #[test]
        fn returns_task_fragment_without_id_for_file_and_image_values_in_relation() {
            let property_map = vec![BettyPropertyMap {
                key: vec![BettyPropertyPath {
                    kind: "BELONGS_TO".to_string(),
                    name: "user".to_string(),
                    object_fields: None,
                }],
                value: Some(
                    json!({
                        "id": 1,
                        "name": "John",
                        "avatar": { "url": "https://example.com/a.png", "name": "a.png" },
                        "resume": { "url": "https://example.com/r.pdf", "name": "r.pdf" }
                    })
                    .to_string(),
                ),
            }];

            let fragment = parse_to_gql_fragment("Task", property_map);

            assert_eq!(
                fragment.minify(),
                GraphQL {
                    gql: r#"
fragment taskFields on Task {
    id
    user {
        avatar
        id
        name
        resume
    }
}"#
                    .to_string(),
                    name: "taskFields".to_string(),
                }
                .minify()
            );
        }

        fn has_many(name: &str, value: serde_json::Value) -> BettyPropertyMap {
            BettyPropertyMap {
                key: vec![BettyPropertyPath {
                    kind: "HAS_MANY".to_string(),
                    name: name.to_string(),
                    object_fields: None,
                }],
                value: Some(value.to_string()),
            }
        }

        #[test]
        fn returns_task_fragment_without_id_for_file_and_image_values_in_collection() {
            let property_map = vec![has_many(
                "users",
                json!([
                    {
                        "id": 1,
                        "name": "John",
                        "avatar": { "url": "https://example.com/a.png", "name": "a.png" },
                        "resume": { "url": "https://example.com/r.pdf", "name": "r.pdf" }
                    },
                    { "id": 2, "name": "Jane", "avatar": null, "resume": null }
                ]),
            )];

            let fragment = parse_to_gql_fragment("Task", property_map);

            assert_eq!(
                fragment.minify(),
                GraphQL {
                    gql: r#"
fragment taskFields on Task {
    id
    users {
        avatar
        id
        name
        resume
    }
}"#
                    .to_string(),
                    name: "taskFields".to_string(),
                }
                .minify()
            );
        }

        #[test]
        fn returns_task_fragment_without_id_for_file_collection_in_collection() {
            let property_map = vec![has_many(
                "users",
                json!([{
                    "id": 1,
                    "documents": [
                        { "url": "https://example.com/a.pdf", "name": "a.pdf" },
                        { "url": "https://example.com/b.pdf", "name": "b.pdf" }
                    ]
                }]),
            )];

            let fragment = parse_to_gql_fragment("Task", property_map);

            assert_eq!(
                fragment.minify(),
                GraphQL {
                    gql: r#"
fragment taskFields on Task {
    id
    users {
        documents
        id
    }
}"#
                    .to_string(),
                    name: "taskFields".to_string(),
                }
                .minify()
            );
        }

        #[test]
        fn returns_empty_when_model_missing() {
            let property_map = vec![BettyPropertyMap {
                key: vec![BettyPropertyPath {
                    kind: "STRING".to_string(),
                    name: "name".to_string(),
                    object_fields: None,
                }],
                value: None,
            }];

            let model_name = "";

            let fragment = parse_to_gql_fragment(model_name, property_map);

            assert_eq!(
                fragment.minify(),
                GraphQL {
                    gql: "".to_string(),
                    name: "".to_string()
                }
                .minify()
            );
        }
    }

    mod parse_assigned_properties {
        use serde_json::json;

        use super::*;

        #[test]
        fn parse_assigned_propertie_should_create_simple_input_variables() {
            let property_map = vec![BettyPropertyMap {
                key: vec![BettyPropertyPath {
                    kind: "STRING".to_string(),
                    name: "name".to_string(),
                    object_fields: None,
                }],
                value: Some("New Task".to_string()),
            }];

            let assigned_properties = parse_assigned_properties(property_map);
            let expected_result: serde_json::Value = json!({ "name": "New Task" });
            assert_eq!(assigned_properties, expected_result,);
        }

        #[test]
        fn parse_assigned_propertie_should_create_nested_input_variables() {
            let property_map = vec![
                BettyPropertyMap {
                    key: vec![BettyPropertyPath {
                        kind: "STRING".to_string(),
                        name: "name".to_string(),
                        object_fields: None,
                    }],
                    value: Some("test".to_string()),
                },
                BettyPropertyMap {
                    key: vec![BettyPropertyPath {
                        kind: "HAS_MANY".to_string(),
                        name: "abilities".to_string(),
                        object_fields: None,
                    }],
                    value: Some(serde_json::json!([1, 2, 3]).to_string()),
                },
            ];

            let assigned_properties = parse_assigned_properties(property_map);
            let expected_result: serde_json::Value =
                json!({ "name": "test", "abilities": {"id": [1, 2, 3]} });
            assert_eq!(assigned_properties, expected_result,);
        }

        #[test]
        fn empty_has_and_belongs_to_many_should_wrap_in_id_object() {
            let property_map = vec![
                BettyPropertyMap {
                    key: vec![BettyPropertyPath {
                        kind: "STRING".to_string(),
                        name: "title".to_string(),
                        object_fields: None,
                    }],
                    value: Some("Assign empty collection".to_string()),
                },
                BettyPropertyMap {
                    key: vec![BettyPropertyPath {
                        kind: "HAS_AND_BELONGS_TO_MANY".to_string(),
                        name: "tags".to_string(),
                        object_fields: None,
                    }],
                    value: Some(serde_json::json!([]).to_string()),
                },
            ];

            let assigned_properties = parse_assigned_properties(property_map);
            let expected_result: serde_json::Value =
                json!({ "title": "Assign empty collection", "tags": {"id": []} });
            assert_eq!(assigned_properties, expected_result);
        }

        fn belongs_to(name: &str, value: Option<serde_json::Value>) -> BettyPropertyMap {
            BettyPropertyMap {
                key: vec![BettyPropertyPath {
                    kind: "BELONGS_TO".to_string(),
                    name: name.to_string(),
                    object_fields: None,
                }],
                value: value.map(|value| value.to_string()),
            }
        }

        #[test]
        fn belongs_to_is_sent_as_id_object_so_data_api_can_replace_placeholder_ids() {
            let property_map = vec![
                belongs_to("customer", Some(json!({ "id": 7, "name": "Ann" }))),
                belongs_to("product", Some(json!({ "id": "-1" }))),
                belongs_to("store", Some(json!(3))),
                belongs_to("employee", None),
            ];

            let assigned_properties = parse_assigned_properties(property_map);
            let expected_result: serde_json::Value = json!({
                "customer": {"id": 7},
                "product": {"id": "-1"},
                "store": {"id": 3},
                "employee": null
            });
            assert_eq!(assigned_properties, expected_result);
        }
    }

    #[test]
    fn format_input_mutation_should_return_correct_mutation() {
        let mutation_name = "createuser";
        let model_name = "user";

        assert_eq!(
            graphql_minify::minify(format_input_mutation(mutation_name, model_name)),
            graphql_minify::minify(
                r#"
mutation ($input: userInput, $validationSets: [String]) {
  createuser(input: $input, validationSets: $validationSets) {
    id
  }
}"#
            ),
        );
    }

    #[test]
    fn format_update_mutation_should_return_correct_mutation() {
        let mutation_name = "updateuser";
        let model_name = "user";

        assert_eq!(
            graphql_minify::minify(format_update_mutation(mutation_name, model_name)),
            graphql_minify::minify(
                r#"
mutation ($id: Int!, $input: userInput, $validationSets: [String]) {
  updateuser(id: $id, input: $input, validationSets: $validationSets) {
    id
  }
}"#
            ),
        );
    }

    #[test]
    fn format_delete_mutation_should_return_correct_mutation() {
        let mutation_name = "deleteuser";

        assert_eq!(
            graphql_minify::minify(format_delete_mutation(mutation_name)),
            graphql_minify::minify(
                r#"
mutation ($id: Int!) {
  deleteuser(id: $id) {
    id
  }
}"#
            ),
        );
    }

    #[test]
    fn is_pending_id_should_only_match_capture_placeholders() {
        assert!(is_pending_id("-1"));
        assert!(is_pending_id("-42"));
        assert!(!is_pending_id("1"));
        assert!(!is_pending_id("42"));
        assert!(!is_pending_id("c7a0e4d6-3c6b-4a4d-9d6f-2f0b7f1f2a3b"));
    }

    #[test]
    fn pending_record_should_combine_placeholder_id_with_assigned_properties() {
        let assigned_properties = serde_json::json!({ "name": "Pikachu", "trainer": { "id": 7 } });

        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&pending_record("-1", &assigned_properties))
                .unwrap(),
            serde_json::json!({ "id": "-1", "name": "Pikachu", "trainer": { "id": 7 } })
        );
    }

    #[test]
    fn get_record_id_should_get_id_from_request_result() {
        let mutation_name = "createuser";
        let request_result =
            serde_json::json!({ "data": { mutation_name: { "id": "uuid" } } }).to_string();

        assert_eq!(
            get_record_id(&request_result, mutation_name),
            Ok("uuid".to_string())
        );
    }

    #[test]
    fn create_fetch_record_query_should_create_the_correct_query() {
        let model_name = "createuser";
        let query_name = format!("one{model_name}");
        let fragment = GraphQL {
            gql: "empty".to_string(),
            name: "createuser".to_string(),
        }
        .minify();

        let expected_result = r#"empty
        query($where: createuserFilterInput) {
            onecreateuser(where: $where) {
                ...createuser
            }
        }"#;

        let result = create_fetch_record_query(model_name, &query_name, &fragment);

        assert_eq!(result, expected_result);
    }
}
