use serde::Deserialize;
use tauri::menu::{ContextMenu, Menu, MenuItem, PredefinedMenuItem, SubmenuBuilder};
use tauri::{AppHandle, LogicalPosition, Position, WebviewWindow, Wry};
use crate::i18n::{t, t_with};
use crate::spellchecker::SpellcheckerManager;

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct ContextMenuEditFlags {
    #[serde(default)]
    pub can_cut: bool,
    #[serde(default)]
    pub can_copy: bool,
    #[serde(default)]
    pub can_paste: bool,
    #[serde(default)]
    pub can_edit_richly: bool,
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct EditorContextMenuParams {
    #[serde(default)]
    pub is_editable: bool,
    #[serde(default)]
    pub has_image_contents: bool,
    #[serde(default)]
    pub selection_text: String,
    pub word_under_cursor: Option<String>,
    pub input_field_type: Option<String>,
    #[serde(default)]
    pub edit_flags: ContextMenuEditFlags,
    #[serde(default)]
    pub x: f64,
    #[serde(default)]
    pub y: f64,
}

pub fn show_editor_context_menu(
    app: &AppHandle<Wry>,
    window: &WebviewWindow<Wry>,
    params: &EditorContextMenuParams,
    spellchecker: &SpellcheckerManager,
) -> tauri::Result<()> {
    let is_inside_editor = params.is_editable
        && params.input_field_type.as_deref().unwrap_or("").is_empty()
        && params.edit_flags.can_edit_richly;

    if !is_inside_editor && !params.has_image_contents {
        return Ok(());
    }

    let trimmed_sel = params.selection_text.trim();
    let has_text = !trimmed_sel.is_empty();
    let can_cut = has_text && params.edit_flags.can_cut && params.edit_flags.can_copy;
    let can_copy = can_cut || params.has_image_contents;

    let candidate_word = if has_text {
        trimmed_sel.to_string()
    } else if !params.has_image_contents {
        params.word_under_cursor.clone().unwrap_or_default()
    } else {
        String::new()
    };
    let word_trim = candidate_word.trim();
    let is_single_word = !word_trim.is_empty() && !word_trim.contains(char::is_whitespace);

    let (is_misspelled, suggestions) = if is_inside_editor && spellchecker.is_enabled() && is_single_word {
        spellchecker.check_word(word_trim)
    } else {
        (false, Vec::new())
    };

    let menu = Menu::new(app)?;

    if cfg!(target_os = "macos") && has_text {
        let lookup = MenuItem::with_id(
            app,
            format!("cm.lookup:{}", trimmed_sel),
            t_with("contextMenu.lookUp", &[("selection", trimmed_sel)]),
            true,
            None::<&str>,
        )?;
        menu.append(&lookup)?;
        menu.append(&PredefinedMenuItem::separator(app)?)?;
    }

    if is_inside_editor && !params.has_image_contents && spellchecker.is_enabled() {
        let mut spell_builder = SubmenuBuilder::new(app, t("contextMenu.spelling"));
        if !cfg!(target_os = "macos") {
            let change_lang = MenuItem::with_id(
                app,
                "cm.spell.switch-language",
                t("contextMenu.changeLanguage"),
                true,
                None::<&str>,
            )?;
            spell_builder = spell_builder.item(&change_lang);
        }

        if is_misspelled && !word_trim.is_empty() {
            let add_dict = MenuItem::with_id(
                app,
                format!("cm.spell.add:{}", word_trim),
                t("contextMenu.addToDictionary"),
                true,
                None::<&str>,
            )?;
            spell_builder = spell_builder.item(&add_dict);

            if !suggestions.is_empty() {
                spell_builder = spell_builder.separator();
                for s in suggestions {
                    let rep = MenuItem::with_id(
                        app,
                        format!("cm.spell.replace:{}|{}", word_trim, s),
                        s,
                        true,
                        None::<&str>,
                    )?;
                    spell_builder = spell_builder.item(&rep);
                }
            }
        } else {
            let edit_dict = MenuItem::with_id(
                app,
                "cm.spell.edit-dictionary",
                t("contextMenu.editDictionary"),
                true,
                None::<&str>,
            )?;
            spell_builder = spell_builder.item(&edit_dict);
        }

        menu.append(&spell_builder.build()?)?;
        menu.append(&PredefinedMenuItem::separator(app)?)?;
    }

    if is_inside_editor {
        let ins_before = MenuItem::with_id(
            app,
            "cm.insert-before",
            t("contextMenu.insertParagraphBefore"),
            true,
            None::<&str>,
        )?;
        let ins_after = MenuItem::with_id(
            app,
            "cm.insert-after",
            t("contextMenu.insertParagraphAfter"),
            true,
            None::<&str>,
        )?;
        menu.append(&ins_before)?;
        menu.append(&ins_after)?;
        menu.append(&PredefinedMenuItem::separator(app)?)?;
    }

    let cut = MenuItem::with_id(
        app,
        "cm.cut",
        t("contextMenu.cut"),
        can_cut,
        None::<&str>,
    )?;
    let copy = MenuItem::with_id(
        app,
        "cm.copy",
        t("contextMenu.copy"),
        can_copy,
        None::<&str>,
    )?;
    let paste = MenuItem::with_id(
        app,
        "cm.paste",
        t("contextMenu.paste"),
        params.edit_flags.can_paste,
        None::<&str>,
    )?;
    let copy_rich = MenuItem::with_id(
        app,
        "cm.copy-as-rich",
        t("contextMenu.copyAsRich"),
        can_copy,
        None::<&str>,
    )?;
    let copy_html = MenuItem::with_id(
        app,
        "cm.copy-as-html",
        t("contextMenu.copyAsHtml"),
        can_copy,
        None::<&str>,
    )?;
    let paste_plain = MenuItem::with_id(
        app,
        "cm.paste-as-plain-text",
        t("contextMenu.pasteAsPlainText"),
        params.edit_flags.can_paste,
        None::<&str>,
    )?;

    menu.append(&cut)?;
    menu.append(&copy)?;
    menu.append(&paste)?;
    if is_inside_editor {
        menu.append(&PredefinedMenuItem::separator(app)?)?;
        menu.append(&copy_rich)?;
        menu.append(&copy_html)?;
        menu.append(&paste_plain)?;
    }

    let _ = menu.popup_at(
        window.as_ref().window(),
        Position::Logical(LogicalPosition::new(params.x, params.y)),
    );
    Ok(())
}
