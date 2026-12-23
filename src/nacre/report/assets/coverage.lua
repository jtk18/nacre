
local M = {}

-- Configuration defaults - can be overridden via vim.g variables
local config = {
  -- Colors
  cover_fg = vim.g.devel_cover_fg or "Green",
  error_fg = vim.g.devel_cover_error_fg or "Red",
  cover_bg = vim.g.devel_cover_bg or nil,
  error_bg = vim.g.devel_cover_error_bg or nil,
  valid_bg = vim.g.devel_cover_valid_bg or nil,
  old_bg = vim.g.devel_cover_old_bg or nil,

  -- Sign text - can be customized
  signs = vim.g.devel_cover_signs or {
    pod = "P ",
    subroutine = "R ",
    statement = "S ",
    branch = "B ",
    condition = "C "
  },

  -- Line highlight groups
  linehl_cover = vim.g.devel_cover_linehl or "cov",
  linehl_error = vim.g.devel_cover_linehl_error or "err",

  -- Additional highlight options
  cterm = vim.g.devel_cover_cterm or "bold",
  gui = vim.g.devel_cover_gui or "bold",

  -- Sign column configuration
  sign_group = vim.g.devel_cover_sign_group or "DevelCover",
  sign_priority = vim.g.devel_cover_sign_priority or 1,
}

-- Build highlight group definitions dynamically
local function create_highlight_groups()
  local types = { "pod", "subroutine", "statement", "branch", "condition" }

  for _, type_name in ipairs(types) do
    -- Normal coverage highlight
    local hl_opts = {
      fg = config.cover_fg,
      bold = config.cterm == "bold" or config.gui == "bold",
    }
    if config.cover_bg then
      hl_opts.bg = config.cover_bg
    end
    vim.api.nvim_set_hl(0, "cov_" .. type_name, hl_opts)

    -- Error coverage highlight
    local err_hl_opts = {
      fg = config.error_fg,
      bold = config.cterm == "bold" or config.gui == "bold",
    }
    if config.error_bg then
      err_hl_opts.bg = config.error_bg
    end
    vim.api.nvim_set_hl(0, "cov_" .. type_name .. "_error", err_hl_opts)
  end
end

-- Create highlight groups
create_highlight_groups()

-- Create line highlight groups for covered/error lines
if config.cover_bg then
  vim.api.nvim_set_hl(0, config.linehl_cover, { bg = config.cover_bg })
end
if config.error_bg then
  vim.api.nvim_set_hl(0, config.linehl_error, { bg = config.error_bg })
end

-- Build sign definitions dynamically
local function create_sign_definitions()
  local types = { "pod", "subroutine", "statement", "branch", "condition" }

  for _, type_name in ipairs(types) do
    -- Normal coverage sign
    vim.fn.sign_define(type_name, {
      text = config.signs[type_name],
      linehl = config.linehl_cover,
      texthl = "cov_" .. type_name
    })

    -- Error coverage sign
    vim.fn.sign_define(type_name .. "_error", {
      text = config.signs[type_name],
      linehl = config.linehl_error,
      texthl = "cov_" .. type_name .. "_error"
    })
  end
end

-- Create sign definitions
create_sign_definitions()

-- Functions for handling coverage age
function M.coverage_old(filename)
  -- This function is called when coverage data is older than the file
  if config.old_bg then
    M.set_background(config.old_bg)
  end
end

function M.coverage_valid(filename)
  -- This function is called when coverage data is current
  if config.valid_bg then
    M.set_background(config.valid_bg)
  end
end

-- Helper function to set background colors for all coverage types
function M.set_background(bg)
  local types = { "pod", "subroutine", "statement", "branch", "condition" }

  -- Update highlight groups for coverage sign characters with new background
  for _, type_name in ipairs(types) do
    -- Get existing highlight and create new options table for normal coverage
    local hl = vim.api.nvim_get_hl(0, { name = "cov_" .. type_name })
    local new_hl = {
      fg = hl.fg,
      bg = bg,
      bold = hl.bold,
      italic = hl.italic,
      underline = hl.underline,
    }
    vim.api.nvim_set_hl(0, "cov_" .. type_name, new_hl)

    -- Get existing highlight and create new options table for error coverage
    local err_hl = vim.api.nvim_get_hl(0, { name = "cov_" .. type_name .. "_error" })
    local new_err_hl = {
      fg = err_hl.fg,
      bg = bg,
      bold = err_hl.bold,
      italic = err_hl.italic,
      underline = err_hl.underline,
    }
    vim.api.nvim_set_hl(0, "cov_" .. type_name .. "_error", new_err_hl)
  end

  -- Redefine all signs with updated texthl (no numhl to avoid affecting line numbers)
  for _, type_name in ipairs(types) do
    -- Normal coverage sign
    vim.fn.sign_define(type_name, {
      text = config.signs[type_name],
      linehl = config.linehl_cover,
      texthl = "cov_" .. type_name
    })

    -- Error coverage sign
    vim.fn.sign_define(type_name .. "_error", {
      text = config.signs[type_name],
      linehl = config.linehl_error,
      texthl = "cov_" .. type_name .. "_error"
    })
  end

  -- Force a refresh by issuing redraw commands
  vim.cmd("redraw!")
  vim.cmd("redrawstatus!")
end

-- Load local configuration if it exists
local config_path = vim.fn.stdpath("config") .. "/lua/devel-cover.lua"
if vim.fn.filereadable(config_path) == 1 then
  print("Reading local config from " .. config_path)
  dofile(config_path)
end

local types = {@TYPES@}


local coverage = {
@COVERAGE@}

local cov_time = @COV_TIME@

-- Find coverage data for a given filename
local function coverage_for(filename)
  local fn_len = string.len(filename)
  for cf, _ in pairs(coverage) do
    local f = string.gsub(cf, "^blib/", "")
    local match_pos = string.find(filename, f .. "$")
    if match_pos and match_pos <= fn_len then
      return coverage[cf]
    end
  end

  print("No coverage recorded for " .. filename)
  return {}
end

local signs = {}
local sign_num = 1

-- Remove coverage signs from a file
local function del_coverage_signs(filename)
  if signs[filename] then
    local s = signs[filename]
    for line, id in pairs(s) do
      vim.fn.sign_unplace(config.sign_group, { id = id })
    end
    signs[filename] = {}
  end
end

-- Add coverage signs to a file
local function add_coverage_signs(filename)
  local cov = coverage_for(filename)
  if vim.tbl_isempty(cov) then
    return
  end

  local file_time = vim.fn.getftime(filename)
  local needs_refresh = false

  -- Check if we already have signs and background is changing
  if signs[filename] and not vim.tbl_isempty(signs[filename]) then
    needs_refresh = true
  end

  if file_time > cov_time then
    print("File is newer than coverage run of " .. os.date("%c", cov_time))
    M.coverage_old(filename)
  else
    M.coverage_valid(filename)
  end

  -- If background changed and we had existing signs, refresh them
  if needs_refresh then
    del_coverage_signs(filename)
  end

  if not signs[filename] then
    signs[filename] = {}
  end
  local s = signs[filename]

  -- Process types in reverse order for proper priority
  local reversed_types = {}
  for i = #types, 1, -1 do
    table.insert(reversed_types, types[i])
  end

  for _, type_name in ipairs(reversed_types) do
    if cov[type_name] then
      for _, line in ipairs(cov[type_name]) do
        if not s[line] then
          local id = sign_num
          sign_num = sign_num + 1
          s[line] = id

          -- Validate parameters before placing sign
          local bufnr = vim.fn.bufnr(filename)
          if bufnr == -1 then
            -- Buffer doesn't exist, skip this sign
            goto continue
          end

          -- Validate line number
          local line_count = vim.api.nvim_buf_line_count(bufnr)
          if line > line_count then
            -- Line doesn't exist in buffer, skip this sign
            goto continue
          end

          -- Place the sign with buffer number instead of filename for better reliability
          local success, err = pcall(vim.fn.sign_place, id, config.sign_group, type_name, bufnr, { lnum = line, priority = config.sign_priority })
          if not success then
            print("Warning: Failed to place coverage sign: " .. err)
          end

          ::continue::
        end
      end
    end
  end
end


-- User commands
vim.api.nvim_create_user_command("Cov", function()
  add_coverage_signs(vim.fn.expand("%:p"))
end, {})

vim.api.nvim_create_user_command("Uncov", function()
  del_coverage_signs(vim.fn.expand("%:p"))
end, {})

-- Clear all existing Devel::Cover signs from all buffers when loading new coverage data
-- This ensures old signs don't persist when coverage.lua is reloaded
local function clear_all_coverage_signs()
  -- Get all existing signs in the Devel::Cover group across all buffers
  vim.fn.sign_unplace(config.sign_group)

  -- Clear the signs tracking table
  signs = {}
  sign_num = 1
end

-- Clear old signs when script loads
clear_all_coverage_signs()

-- Auto commands for coverage display
local augroup = vim.api.nvim_create_augroup("devel-cover", { clear = true })

-- Show signs automatically for all known files
for filename, _ in pairs(coverage) do
  vim.api.nvim_create_autocmd("BufReadPost", {
    group = augroup,
    pattern = filename,
    callback = function()
      add_coverage_signs(vim.fn.expand("%:p"))
    end
  })

  local f = string.gsub(filename, "^blib/", "")
  if filename ~= f then
    vim.api.nvim_create_autocmd("BufReadPost", {
      group = augroup,
      pattern = f,
      callback = function()
        add_coverage_signs(vim.fn.expand("%:p"))
      end
    })
  end
end

-- Apply coverage to current buffer
add_coverage_signs(vim.fn.expand("%:p"))

return M
